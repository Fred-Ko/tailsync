use super::{Runtime, State, ipc};
use crate::{Action, Home, Tailnet, config::write_json, discover, network::Identity};
use anyhow::{Context, Result};
use parking_lot::RwLock;
use std::{
    net::{SocketAddr, TcpListener},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const RELOAD: mio::Token = mio::Token(0);
const INCOMING: mio::Token = mio::Token(1);
const NETWORK_INTERVAL: Duration = Duration::from_secs(3);
const ACCEPT_BATCH: usize = 16;
const MAX_INCOMING: usize = 32;

impl Home {
    pub fn reload(&self) {
        let _ = self.command(Action::Reload);
    }

    pub fn run(&self) -> Result<()> {
        self.serve(discover)
    }

    pub(super) fn serve(&self, status: impl Fn() -> Result<Tailnet>) -> Result<()> {
        let lock = crate::config::lock(&self.0.join("engine.lock"))?;
        let mut poller = mio::Poll::new()?;
        let reload = mio::Waker::new(poller.registry(), RELOAD)?;
        let rt = Arc::new(Runtime {
            home: self.clone(),
            identity: Identity::load(self)?,
            state: RwLock::new(State::default()),
            shutdown: AtomicBool::new(false),
            reload,
            pending: AtomicUsize::new(0),
        });
        let token = uuid::Uuid::new_v4().simple().to_string();
        let listener = ipc::bind(&token)?;
        let endpoint = self.0.join("engine.json");
        if let Err(error) = rt.configure().and_then(|()| write_json(&endpoint, &token)) {
            rt.stop_nodes()?;
            return Err(error);
        }
        self.record("started", None, None, None);
        let commands = rt.clone();
        let server = thread::spawn(move || {
            ipc::serve(
                listener,
                &commands.shutdown,
                || commands.snapshot(),
                |action| commands.action(action),
            )
        });
        let result = listen(&rt, &mut poller, status);
        // 설정 오류로 끝날 때는 명령 대기열과 engine.json 모두 신뢰할 수 없다.
        let wake = if !rt.shutdown.swap(true, Ordering::AcqRel) {
            ipc::wake(&token)
        } else {
            Ok(())
        };
        let writes = rt.stop_nodes();
        let ipc = wake.and_then(|()| {
            server
                .join()
                .map_err(|_| anyhow::anyhow!("The IPC worker stopped unexpectedly"))
        });
        self.record("stopped", None, None, None);
        let cleanup = match std::fs::remove_file(endpoint) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
        drop(lock);
        let stopped = result.and(writes).and(cleanup);
        match ipc {
            Ok(reply) => {
                if let Some(reply) = reply {
                    reply.complete(&stopped);
                }
                stopped
            }
            Err(error) => stopped.and(Err(error)),
        }
    }
}

fn listen(
    rt: &Arc<Runtime>,
    poller: &mut mio::Poll,
    status: impl Fn() -> Result<Tailnet>,
) -> Result<()> {
    let mut socket: Option<mio::net::TcpListener> = None;
    let mut events = mio::Events::with_capacity(8);
    let mut poll = true;
    let mut last = Instant::now();
    while !rt.shutdown.load(Ordering::Relaxed) {
        if poll || last.elapsed() >= NETWORK_INTERVAL {
            poll = false;
            last = Instant::now();
            refresh_network(rt, poller, &mut socket, &status)?;
        }
        let accepted = accept_ready(rt, socket.as_ref());
        let timeout = if accepted == ACCEPT_BATCH {
            Duration::ZERO
        } else {
            NETWORK_INTERVAL.saturating_sub(last.elapsed())
        };
        if let Err(e) = poller.poll(&mut events, Some(timeout)) {
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e.into());
        }
        if events.iter().any(|event| event.token() == RELOAD)
            && !rt.shutdown.load(Ordering::Relaxed)
        {
            rt.configure()?;
            poll = true;
        }
    }
    Ok(())
}

fn refresh_network(
    rt: &Arc<Runtime>,
    poller: &mio::Poll,
    socket: &mut Option<mio::net::TcpListener>,
    status: impl Fn() -> Result<Tailnet>,
) -> Result<()> {
    let result = (|| -> Result<()> {
        let network = status()?;
        let address = network.local_ip();
        let address = {
            let mut state = rt.state.write();
            state.network = network;
            SocketAddr::new(address?, state.settings.port)
        };
        if socket.as_ref().and_then(|l| l.local_addr().ok()) != Some(address) {
            let new =
                TcpListener::bind(address).with_context(|| format!("cannot bind {address}"))?;
            new.set_nonblocking(true)?;
            let mut new = mio::net::TcpListener::from_std(new);
            poller
                .registry()
                .register(&mut new, INCOMING, mio::Interest::READABLE)?;
            *socket = Some(new);
            for n in rt.nodes() {
                n.wake();
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let previously_connected = socket.take().is_some();
        rt.state.write().network = Tailnet::default();
        if previously_connected {
            for n in rt.nodes() {
                n.halt();
            }
            rt.configure()?;
        }
    }
    rt.state.write().network_error = result.err().map(|e| format!("{e:#}"));
    Ok(())
}

fn accept_ready(rt: &Arc<Runtime>, socket: Option<&mio::net::TcpListener>) -> usize {
    // Drain readiness before sleeping. Yield to control messages every
    // 16 accepts even if the peer keeps the backlog continuously full.
    let mut accepted = 0;
    if let Some(listener) = socket {
        while accepted < ACCEPT_BATCH {
            let Ok((conn, addr)) = listener.accept() else {
                break;
            };
            accepted += 1;
            if rt.pending.load(Ordering::Relaxed) >= MAX_INCOMING {
                continue;
            }
            let r = rt.clone();
            r.pending.fetch_add(1, Ordering::Relaxed);
            thread::spawn(move || {
                if let Err(_error) = r.accept(conn.into(), addr.ip()) {
                    #[cfg(test)]
                    eprintln!("inbound: {_error:#}");
                }
                r.pending.fetch_sub(1, Ordering::Relaxed);
            });
        }
    }
    accepted
}

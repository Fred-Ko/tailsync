BEGIN IMMEDIATE;
CREATE TABLE files(
    rev INTEGER PRIMARY KEY AUTOINCREMENT,
    k TEXT NOT NULL UNIQUE, path TEXT NOT NULL, size INTEGER NOT NULL,
    mtime INTEGER NOT NULL, hash TEXT NOT NULL, clock BLOB NOT NULL, source TEXT NOT NULL
);
CREATE INDEX deletions ON files(rev) WHERE hash='' AND source='';
CREATE INDEX content ON files(hash) WHERE hash!='' AND hash!='dir';
CREATE TABLE counts(files INTEGER, bytes INTEGER, deleted INTEGER, approved INTEGER);
INSERT INTO counts VALUES(0,0,0,0);
CREATE TRIGGER increase AFTER INSERT ON files BEGIN
    UPDATE counts SET files=files+(NEW.hash NOT IN ('','dir')), bytes=bytes+NEW.size, deleted=deleted+(NEW.hash='');
END;
CREATE TRIGGER decrease AFTER DELETE ON files BEGIN
    UPDATE counts SET files=files-(OLD.hash NOT IN ('','dir')), bytes=bytes-OLD.size, deleted=deleted-(OLD.hash='');
END;
CREATE TABLE cursors(peer TEXT PRIMARY KEY,rev INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE history(id TEXT PRIMARY KEY,path TEXT NOT NULL,time INTEGER NOT NULL,size INTEGER NOT NULL,hash TEXT NOT NULL,kind TEXT NOT NULL,resolved INTEGER NOT NULL DEFAULT 0);
CREATE INDEX timeline ON history(time DESC);
CREATE INDEX copies ON history(hash);
CREATE TABLE journal(path TEXT PRIMARY KEY,entry BLOB NOT NULL);
PRAGMA user_version=1;
COMMIT;

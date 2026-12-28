WITH
versions AS (
    SELECT rowid AS seq, id, path, time, size,
        CASE WHEN time > ?1 - 86400 THEN 0
             WHEN time > ?1 - 604800 THEN 3600
             WHEN time > ?1 - 2592000 THEN 86400
             ELSE 604800 END AS width
    FROM history
    WHERE resolved OR kind NOT LIKE 'conflict%'
),
ranked AS (
    SELECT *, row_number() OVER (
        PARTITION BY path, width, time / nullif(width, 0)
        ORDER BY time DESC, seq DESC
    ) AS position
    FROM versions
),
eligible AS (
    SELECT *, time > ?1 - 7776000 AND (width = 0 OR position = 1) AS keep
    FROM ranked
),
budget AS (
    SELECT id, keep, sum(size * keep) OVER (ORDER BY time DESC, seq DESC) AS used
    FROM eligible
)
INSERT INTO expired SELECT id FROM budget WHERE NOT keep OR used > ?2

-- Version 20: GPUs rented from RunPod to train LoRAs on.
--
-- A rental is what the user approved: which GPUs at which hourly price, and what it may cost in
-- all. It is open until `closed` (ms), and `why` says how it ended. `gpus` is JSON, in the order
-- to try them: [{"id", "price"}]. `template`, `disk_gb` and `idle_minutes` are the settings as
-- they were then. `model`: the base model a pod must have downloaded to be ready; NULL: none.
CREATE TABLE rentals (
    id TEXT PRIMARY KEY NOT NULL,
    gpus TEXT NOT NULL,
    template TEXT NOT NULL,
    disk_gb INTEGER NOT NULL,
    idle_minutes INTEGER NOT NULL,
    cap_usd INTEGER NOT NULL,
    model TEXT,
    created INTEGER NOT NULL,
    closed INTEGER,
    why TEXT
);
-- one at a time
CREATE UNIQUE INDEX rentals_open ON rentals ((closed IS NULL)) WHERE closed IS NULL;
-- The pods of a rental: more than one when the first were too slow. A pod is written here before
-- RunPod is asked for it, by the name it gets there, so one whose answer is lost is found again.
-- `state`: creating, starting, ready, ending or gone; only a pod RunPod no longer has is gone.
-- `password` is AI Toolkit's on that pod. `price` is dollars an hour. `stop_at`: when RunPod stops
-- it by itself, should Nektar not be there to move that on. Times are in ms.
CREATE TABLE pods (
    name TEXT PRIMARY KEY NOT NULL,
    rental_id TEXT NOT NULL REFERENCES rentals (id),
    runpod_id TEXT,
    password TEXT NOT NULL,
    state TEXT NOT NULL,
    gpu TEXT NOT NULL,
    price REAL NOT NULL,
    data_center TEXT,
    created INTEGER NOT NULL,
    idle_since INTEGER,
    stop_at INTEGER NOT NULL,
    ended INTEGER,
    slow INTEGER NOT NULL DEFAULT 0,
    why TEXT
);
-- and never two at once, whatever asks for them
CREATE UNIQUE INDEX pods_live ON pods ((state <> 'gone')) WHERE state <> 'gone';

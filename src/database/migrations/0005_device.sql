-- device.sqlite migration 5: whether Kron asks GitHub, on start, if there's a
-- newer release. Per device: it's this computer that makes the request.
ALTER TABLE device_settings ADD COLUMN check_for_updates INTEGER NOT NULL DEFAULT 1
    CHECK (check_for_updates IN (0, 1));

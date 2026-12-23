-- What proved that this problem is gone: a session id, or 'scan'. NULL while it is open.
ALTER TABLE findings ADD COLUMN resolved_by TEXT;

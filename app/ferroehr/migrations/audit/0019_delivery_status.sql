-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: what each sink delivered and why its last attempt failed (#7882).
--
-- The facts stand on the sink's cursor, the row every delivery already
-- writes, so they cost no write of their own, every replica answers the same
-- ones, and they outlive a restart. No column is indexed, so the write stays
-- a heap-only update.
--
-- No specification governs where a sender keeps them: our own design.
ALTER TABLE audit.delivery_cursor
    ADD COLUMN delivered_at    timestamptz,
    ADD COLUMN delivered_on    date,
    ADD COLUMN delivered_count bigint NOT NULL DEFAULT 0,
    ADD COLUMN failed_at       timestamptz,
    ADD COLUMN failure         text,
    ADD COLUMN failure_status  integer,
    ADD CONSTRAINT ck_delivery_cursor_count CHECK (delivered_count >= 0),
    ADD CONSTRAINT ck_delivery_cursor_failure
        CHECK (failure IN ('connection', 'tls_handshake', 'timeout', 'write',
                           'not_sent', 'credentials', 'status')),
    ADD CONSTRAINT ck_delivery_cursor_failed
        CHECK ((failed_at IS NULL) = (failure IS NULL)),
    ADD CONSTRAINT ck_delivery_cursor_status
        CHECK ((failure_status IS NOT NULL) = (failure IS NOT DISTINCT FROM 'status'));
COMMENT ON COLUMN audit.delivery_cursor.delivered_at IS
    'When the sink''s repository last accepted a record of this log.';
COMMENT ON COLUMN audit.delivery_cursor.delivered_on IS
    'The UTC day delivered_count counts.';
COMMENT ON COLUMN audit.delivery_cursor.delivered_count IS
    'How many records of this log the repository accepted on delivered_on.';
COMMENT ON COLUMN audit.delivery_cursor.failed_at IS
    'When an attempt to deliver last failed, on every cursor of the sink; NULL once the repository refused a record, which it answered.';
COMMENT ON COLUMN audit.delivery_cursor.failure IS
    'The class of that failure, with no record content.';
COMMENT ON COLUMN audit.delivery_cursor.failure_status IS
    'The HTTP status the repository answered, for the class ''status''.';

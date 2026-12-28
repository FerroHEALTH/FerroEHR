-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- ext: the date/time and duration readings answer NULL for every text they do
-- not read, however long its numbers are.
--
-- An AQL condition and the index entry of an equality call these readings on
-- whatever text a value holds, so a reading that raises fails the query of
-- every caller for one stored text. Two things could raise:
--
--   - a run of digits longer than numeric holds, in a time or a duration. No
--     field of either needs a thousand characters, so a longer text is no value
--     of them (openehr_time_seconds, openehr_duration_seconds);
--   - a time part of more seconds than an interval or a timestamp holds, in the
--     second reading of openehr_timestamp, which runs outside its error trap. A
--     day ends at 24:00:00 (BASE foundation_types master06-time_types.adoc), so
--     a time past it is no time and reads as NULL.
--
-- Every other reading stays what 0002 made it, and so do the comments and the
-- grants, which CREATE OR REPLACE keeps. The functions 0002 measured keep their
-- shape: one comparison more, and no second error trap.
--
-- No index expression calls these functions. Two indexed columns hold what
-- openehr_timestamp answered at the write: context_start of a composition
-- (idx_node_hot_composition_start) and event_time of an event or a history
-- (idx_node_hot_event_time). They are plain columns, so nothing is rebuilt and
-- none is filled again. The commit check refuses an hour 24, a minute 60 and a
-- second 60, so the answers of 0002 and of this file differ for one stored text
-- alone, a time whose fraction makes it longer than 1000 characters: its column
-- keeps the instant, and the function now answers NULL for the same text.
--
-- No openEHR spec governs storage helpers: our own design.
--
-- Runs with search_path = ext.

CREATE OR REPLACE FUNCTION openehr_time_seconds(v text) RETURNS numeric
LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE AS $$
DECLARE
    t     text := v;
    zone  text;
    parts text[];
BEGIN
    IF length(v) > 1000 THEN RETURN NULL; END IF;
    IF left(t, 1) IN ('T', 't') THEN t := substr(t, 2); END IF;
    zone := substring(t FROM '([Zz]|[+-][0-9]{2}:?[0-9]{0,2})$');
    IF zone IS NOT NULL THEN t := substr(t, 1, length(t) - length(zone)); END IF;

    IF position(':' in t) = 0 AND length(t) > 2 THEN
        RETURN CASE
            WHEN translate(substr(t, 1, 2), '0123456789', '') <> ''
              OR (length(t) >= 4 AND translate(substr(t, 3, 2), '0123456789', '') <> '')
              OR (length(t) >= 6 AND (substr(t, 5) = '.'
                  OR translate(substr(t, 5), '0123456789', '') NOT IN ('', '.')))
            THEN NULL
            ELSE substr(t, 1, 2)::numeric * 3600
               + CASE WHEN length(t) >= 4 THEN substr(t, 3, 2)::numeric * 60 ELSE 0 END
               + CASE WHEN length(t) >= 6 THEN substr(t, 5)::numeric ELSE 0 END
        END;
    END IF;

    parts := string_to_array(t, ':');
    RETURN CASE
        WHEN (parts[1] <> '' AND (parts[1] = '.'
              OR translate(parts[1], '0123456789', '') NOT IN ('', '.')))
          OR parts[2] IN ('', '.') OR translate(parts[2], '0123456789', '') NOT IN ('', '.')
          OR parts[3] IN ('', '.') OR translate(parts[3], '0123456789', '') NOT IN ('', '.')
        THEN NULL
        ELSE coalesce(nullif(parts[1], '')::numeric, 0) * 3600
           + coalesce(parts[2]::numeric, 0) * 60
           + coalesce(parts[3]::numeric, 0)
    END;
END $$;

CREATE OR REPLACE FUNCTION openehr_duration_seconds(v text) RETURNS numeric
LANGUAGE sql IMMUTABLE PARALLEL SAFE
RETURN CASE WHEN length(v) <= 1000 AND v ~ '^-?P[^T]*(T.*)?$' THEN
    (CASE WHEN left(v, 1) = '-' THEN -1 ELSE 1 END)
  * (coalesce(substring(substring(v FROM '^-?P([^T]*)') FROM '([0-9]+(\.[0-9]+)?)Y')::numeric, 0) * 365.24 * 86400
   + coalesce(substring(substring(v FROM '^-?P([^T]*)') FROM '([0-9]+(\.[0-9]+)?)M')::numeric, 0) * 30.42 * 86400
   + coalesce(substring(substring(v FROM '^-?P([^T]*)') FROM '([0-9]+(\.[0-9]+)?)W')::numeric, 0) * 7 * 86400
   + coalesce(substring(substring(v FROM '^-?P([^T]*)') FROM '([0-9]+(\.[0-9]+)?)D')::numeric, 0) * 86400
   + coalesce(substring(substring(v FROM '^-?P[^T]*T(.*)$') FROM '([0-9]+(\.[0-9]+)?)H')::numeric, 0) * 3600
   + coalesce(substring(substring(v FROM '^-?P[^T]*T(.*)$') FROM '([0-9]+(\.[0-9]+)?)M')::numeric, 0) * 60
   + coalesce(substring(substring(v FROM '^-?P[^T]*T(.*)$') FROM '([0-9]+(\.[0-9]+)?)S')::numeric, 0))
END;

CREATE OR REPLACE FUNCTION openehr_timestamp(v text) RETURNS timestamptz
LANGUAGE plpgsql STABLE STRICT PARALLEL SAFE AS $$
DECLARE
    s text := replace(v, ',', '.');
BEGIN
    IF (s LIKE '____-__-_____:__%' OR s LIKE '________T__%')
       AND translate(s, '0123456789.:+- TtZz', '') = '' THEN
        BEGIN
            RETURN s::timestamptz;
        EXCEPTION WHEN others THEN
            NULL;
        END;
    END IF;

    DECLARE
        date_part text;
        time_part text;
        sep       integer;
        days      numeric;
        sod       numeric;
        local_ts  timestamp;
    BEGIN
        sep := coalesce(nullif(position('T' in s), 0),
                        nullif(position('t' in s), 0),
                        nullif(position(' ' in s), 0), 0);
        IF sep = 1 OR s ~ '^[0-9]{1,2}:' THEN
            time_part := CASE WHEN sep = 1 THEN substr(s, 2) ELSE s END;
            days := 0;
        ELSE
            date_part := CASE WHEN sep = 0 THEN s ELSE substr(s, 1, sep - 1) END;
            time_part := CASE WHEN sep = 0 THEN '' ELSE substr(s, sep + 1) END;
            IF date_part !~ '^[0-9]{4}(-[0-9]{2}(-[0-9]{2})?|[0-9]{2}([0-9]{2})?)?$'
            THEN RETURN NULL; END IF;
            days := ext.openehr_date_days(date_part);
            IF days IS NULL THEN RETURN NULL; END IF;
        END IF;
        sod := ext.openehr_time_seconds(time_part);
        IF sod IS NULL OR sod > 86400 THEN RETURN NULL; END IF;
        local_ts := (DATE '0001-01-01' + days::integer)::timestamp
                    + make_interval(secs => (sod - ext.openehr_tz_offset_seconds(time_part))::double precision);
        IF time_part ~ '([Zz]|[+-][0-9]{2}:?[0-9]{0,2})$' THEN
            RETURN local_ts AT TIME ZONE 'UTC';
        END IF;
        RETURN local_ts AT TIME ZONE current_setting('TimeZone');
    END;
END $$;

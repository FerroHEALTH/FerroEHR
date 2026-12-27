-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- ext: a time that carries neither a date nor an offset is read in the standard
-- time of the session's zone.
--
-- openehr_timestamp puts such a time on 0001-01-01. In a named zone PostgreSQL
-- answers the local mean time of the place for that day, 0:17:30 east of UTC in
-- Europe/Amsterdam, which no clock has shown since standard time, so 10:45
-- equalled neither 10:45+01:00 nor 10:45+02:00.
--
-- RM data_types master07 asks for the offset of a time so that times of several
-- zones are comparable, and does not say how a time without one compares, so the
-- offset is our own design: the smaller of the two the zone has on 1 January and
-- on 1 July of the current year, which is its standard time in either hemisphere.
-- One offset for all times keeps two times without one in their own order.
--
-- UTC and a fixed offset answer what they answered. A named zone with one offset
-- all year is read at that offset now, and was read at its local mean time too:
-- Asia/Kolkata at +05:53:28, now at +05:30. A date, a date-time and a time with an
-- offset are read as 0008 reads them.
--
-- No stored column holds a time alone: context_start and event_time are read from
-- a DV_DATE_TIME, so nothing is filled again. The comment and the grants of the
-- function stay, as CREATE OR REPLACE keeps them.
--
-- Runs with search_path = ext.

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
        january   timestamp;
        july      timestamp;
        zone      text;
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
        zone := current_setting('TimeZone');
        IF date_part IS NOT NULL THEN
            RETURN local_ts AT TIME ZONE zone;
        END IF;
        january := date_trunc('year', now() AT TIME ZONE 'UTC');
        july := january + interval '6 months';
        RETURN (local_ts - least((january AT TIME ZONE 'UTC') AT TIME ZONE zone - january,
                                 (july AT TIME ZONE 'UTC') AT TIME ZONE zone - july))
               AT TIME ZONE 'UTC';
    END;
END $$;

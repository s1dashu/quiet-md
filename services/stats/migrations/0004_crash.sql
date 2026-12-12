-- Crash reports from the Quiet app (src/crash.rs), one row per crash: where it went wrong
-- ("module + offset" frames, a panic's scrubbed message and source location), the version,
-- the system and a few fixed-name breadcrumbs. No IP, no path, no document content.
-- `sig` groups the same crash: a panic by its location and message, anything else by its
-- signal or exception and the app's top frames (per version and architecture: offsets move).
CREATE TABLE crash_reports (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  rid TEXT NOT NULL,          -- the record's random id: a resend is the same crash
  install TEXT NOT NULL,      -- random id for crash reports (not the usage statistics' one)
  day TEXT NOT NULL,          -- YYYY-MM-DD, UTC, when it crashed
  version TEXT NOT NULL,
  os TEXT NOT NULL,           -- macos, windows, linux, android
  os_major TEXT NOT NULL,     -- 26, 11, '' when unknown
  arch TEXT NOT NULL,
  kind TEXT NOT NULL,         -- panic, ips (macOS's own report), signal, exception
  sig TEXT NOT NULL,
  title TEXT NOT NULL,
  report TEXT NOT NULL,       -- the record as sent (JSON)
  received_at TEXT NOT NULL,  -- the date only
  UNIQUE (install, rid)
);
CREATE INDEX crash_reports_sig ON crash_reports (sig, day);
CREATE INDEX crash_reports_day ON crash_reports (day);

-- What services/stats/symbolicate.mjs made of a crash's frames with that release's debug files.
CREATE TABLE crash_symbols (
  sig TEXT NOT NULL,
  version TEXT NOT NULL,
  os TEXT NOT NULL,
  arch TEXT NOT NULL,
  title TEXT NOT NULL,        -- the first frame of Quiet's own code: function and line
  text TEXT NOT NULL,         -- every frame, one per line
  at TEXT NOT NULL,
  PRIMARY KEY (sig, version, os, arch)
);

# quiet-md-stats

What Quiet counts, what it never counts, and the plan for more: [docs/design/TELEMETRY.md](../../docs/design/TELEMETRY.md).

A Cloudflare Worker that runs once a day (00:30 UTC) and stores Quiet.md's statistics in the D1 database `quiet-md-stats`. Downloads and update checks never pass through it. Two routes take anonymous daily usage counts: `POST telemetry.quiet.md/v1/cli`, the `quiet` command line tool's (`crates/cli/src/usage.rs`), into `cli_reports`, and `POST telemetry.quiet.md/v1/app`, the app's (`src/usage.rs`), into `app_reports`. Both are switched off in the app's Settings › General › Anonymous usage statistics. It reads what Cloudflare and GitHub already count and keeps daily aggregates, which those services don't keep for long (Cloudflare's per-path analytics: 31 days; GitHub: a running total only). No IP addresses are stored.

## What it records

Every number is a row of `metrics`: `(day, metric, dims, value, source)`, `day` in UTC and `dims` a JSON object with sorted keys. A new statistic is a new metric name, not a new table.

| metric | value | dims |
|---|---|---|
| `cdn.downloads` | distinct IPs that downloaded a package from download.quiet.md (a resumed or segmented download counts once) | platform, version (`latest` or `x.y.z`), channel, country |
| `cdn.download_requests` | raw GET requests for packages, for comparison | platform, version, channel, status |
| `update.checks` | distinct IPs that fetched an update manifest | platform, country |
| `update.check_requests` | raw manifest requests | platform |
| `daily.downloads` | distinct IPs per package path that got a 200/206, summed per platform family | platform (`Mac`, `Windows`, `Linux`, `Other`), channel |
| `daily.checks` | distinct IPs that requested an update manifest, whatever the status | platform (`all` or a family) |
| `daily.coverage` | 1: marks a day that has the `daily.*` metrics | none |
| `github.downloads_total` | GitHub's download counter when collected | platform, version, asset |
| `github.downloads` | the counter's increase since the previous day's snapshot | platform, version |
| `github.stars`, `github.forks`, `github.watchers`, `github.open_issues` | the repository's counts when collected (open issues include PRs) | none |
| `site.visitors` | distinct IPs that loaded quiet.md's home page, crawlers left out | country |
| `site.pageviews` | home page loads, crawlers left out | none |
| `cli.users` | installs of `quiet` that reported using it that day (random install id) | os |
| `cli.new` | installs whose first reported day it is | none |
| `cli.runs` | `quiet` commands run (MCP tool calls included; a script is one) | os |
| `cli.errors` | commands that failed | none |
| `cli.commands` | runs per command name | command |
| `cli.versions` | installs per `quiet` version | version |
| `cli.wau`, `cli.mau` | distinct installs that ran `quiet` in the 7 / 30 days ending that day | none |
| `app.users` | app installs opened that day (daily active; random install id, not the CLI's) | os |
| `app.new` | app installs whose first reported day it is | none |
| `app.opens` | times the app was launched or brought to the front, at most once per half hour | os |
| `app.versions` | app installs per version | version |
| `app.wau`, `app.mau` | distinct app installs opened in the 7 / 30 days ending that day: weekly and monthly active by install id (0.2.0 and later, with 匿名使用统计 on) | none |
| `app.retained` | of the app installs first seen that day, those opened again `after` days later (1, 7, 30), filed under the first day; `after: 0` is those installs themselves, the rate's denominator | after |

`channel` is `update` for the in-app updater (curl fetching the versioned `v<x.y.z>/` package its manifest names) and `cdn` for everything else on download.quiet.md: the site, the README and release-note links opened in a browser. The free plan's analytics have no query string or referer, so those links are not told apart.

`cli_reports` keeps one row per UTC day and install: version, os, arch, runs, errors and runs per command (JSON). A client sends finished days when it next runs, so each collection recomputes the `cli.*` metrics of the last 7 days. The route stores no IP and checks every report (shape, a uuid v4 id, days from 40 back to tomorrow, known command names); anything else is a 400. `app_reports` is the same per day and install, with the number of opens instead of runs and commands, and is summed into the `app.*` metrics the same way. The app sends its day so far the same day and the rest later (since 0.2.4), so a day's row keeps the larger `opens` of its reports and `received_at` holds only the date. Each collection recomputes `app.retained` for the cohorts whose installs or returns fall in the last 7 days. To fill it for every cohort (first run, or after a change):

```sh
npx wrangler@4 d1 execute quiet-md-stats --remote --file retention-backfill.sql
```

`downloads_daily` sums `cdn.downloads` and `github.downloads` per day, platform and channel (`cdn`, `update`, `github`). `runs` logs every collection with its row count or error.

```sh
npx wrangler@4 d1 execute quiet-md-stats --remote --command "SELECT * FROM downloads_daily ORDER BY day DESC LIMIT 20"
npx wrangler@4 d1 execute quiet-md-stats --remote --command "SELECT * FROM runs ORDER BY id DESC LIMIT 10"
```

## Crash reports

`POST telemetry.quiet.md/v1/crash` takes one crash record from the app (`src/crash.rs`, sent on the launch after the crash unless Settings › Network & privacy › Send crash reports is off) into `crash_reports`: one row per install and record id (`rid`), with the version, os and its major version, arch, kind (`panic`, `signal`, `exception`, `ips`), a signature `sig` and a one-line title. The route checks the shape strictly (`crashRow` in src/index.js: known fields, lengths, frames as module + hex offset) and stores no IP. `sig` groups reports of one fault: a panic's location and message with numbers made `#`, otherwise the exception and the top five offsets in Quiet's own module. stats.quiet.md's 崩溃 page lists them.

Stacks arrive as module + offset. A release's debug files go to the private R2 bucket `quiet-md-symbols` (never the public downloads) with `scripts/upload-symbols.sh <version> <os>-<arch> <files>` (scripts/release.sh does it for macOS); then

```sh
node symbolicate.mjs              # every signature not yet resolved, against prod (--env staging for the staging database, --all to redo)
```

fetches the symbols into `~/Library/Caches/quiet-md-symbols`, resolves the frames with `atos` (macOS) or `llvm-symbolizer` (Windows, Linux; `brew install llvm`), demangles with `rustfilt` (`cargo install rustfilt`) and stores the result in `crash_symbols`, which the dashboard shows in place of the offsets.

`--env staging` is a copy of this worker on workers.dev (`quiet-md-stats-staging`, D1 `quiet-md-stats-staging`, no cron) for trying the routes; a test build reports there with `QUIET_CRASH_URL=https://quiet-md-stats-staging.sidashu233.workers.dev/v1/crash`.

## Setup

From this directory:

```sh
npx wrangler@4 d1 migrations apply quiet-md-stats --remote   # schema changes: add a file to migrations/ (0002: cli_reports, 0003: app_reports, 0004: crash reports)
npx wrangler@4 secret put CF_API_TOKEN                       # API token: Zone › Analytics › Read on quiet.md
npx wrangler@4 secret put GITHUB_TOKEN                       # optional: any token, for GitHub's higher rate limit
npx wrangler@4 deploy                                        # also attaches telemetry.quiet.md
```

Each run fills in every Cloudflare day since the last successful one, up to `MAX_DAYS` (3) per run. After a longer gap, or for the first fill, run the same collector from a machine:

```sh
CF_API_TOKEN=<token with Analytics Read and D1 Edit> node backfill.mjs [days]
```

Cloudflare only answers for the last 30 days; anything older that was missed is gone.

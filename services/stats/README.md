# quiet-md-stats

What Quiet counts, what it never counts, and the plan for more: [docs/design/TELEMETRY.md](../../docs/design/TELEMETRY.md).

A Cloudflare Worker that runs once a day (00:30 UTC) and stores Quiet.md's statistics in the D1 database `quiet-md-stats`. Update checks never pass through it; downloads and the home page are counted on the way by two others (Own counts). Two routes take anonymous daily usage counts: `POST telemetry.quiet.md/v1/cli`, the `quiet` command line tool's (`crates/cli/src/usage.rs`), into `cli_reports` (its reply names the newest release for the reporting platform, read from `download.quiet.md/latest/update-<platform>.json` and cached an hour, so `quiet` can say a newer one is out without asking anything more), and `POST telemetry.quiet.md/v1/app`, the app's (`src/usage.rs`), into `app_reports`. Both are switched off in the app's Settings › General › Anonymous usage statistics. It reads what Cloudflare and GitHub already count and keeps daily aggregates, which those services don't keep for long (Cloudflare's per-path analytics: 31 days; GitHub: a running total only). No IP addresses are stored.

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
| `active.daily` | copies that read the update policy for the first time that UTC day (Brave-style ping, no id; see Active users) | platform |
| `active.weekly` | the same, first in that ISO week; summed over a week: weekly active | platform |
| `active.monthly` | the same, first in that month; summed over a month: monthly active | platform |
| `site.visitors` | distinct IPs that loaded quiet.md's home page, crawlers left out | country |
| `site.pageviews` | home page loads, crawlers left out | none |
| `daily.sampled`, `site.sampled` | share of the day's requests Cloudflare answered from a sample (distinct IPs come out low then); a later collection that is more sampled than the kept one is dropped | none |
| `own.active_daily`, `own.active_weekly`, `own.active_monthly` | the `active.*` pings, counted as they arrive | platform |
| `own.downloads` | downloads begun, once a day per address, browser and package | platform, version, channel, country |
| `own.download_starts` | every download begun; later pieces of a resumed or segmented one don't count | platform, version, channel |
| `own.site_visitors` | home page visitors, once a day per address and browser, crawlers left out | country |
| `own.site_pageviews` | home page loads, crawlers left out | none |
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
| `app.switch_off` | copies whose user turned a switch off that day (`usage`: Anonymous usage statistics, `updates`: Check for updates automatically), once per copy and switch, no install id | switch, age (`new`: set up less than 7 days ago, `old`, `unknown`) |

`channel` is `update` for the in-app updater (curl fetching the versioned `v<x.y.z>/` package its manifest names) and `cdn` for everything else on download.quiet.md: the site, the README and release-note links opened in a browser. The free plan's analytics have no query string or referer, so those links are not told apart.

`cli_reports` keeps one row per UTC day and install: version, os, arch, runs, errors and runs per command (JSON). A client sends finished days when it next runs, so each collection recomputes the `cli.*` metrics of the last 14 days. A day of nothing but `help` is left out of them: from 0.2.12 to 0.2.21 the app's updater ran each new version once, which counted as `help` on every computer that updated. The route stores no IP and checks every report (shape, a uuid v4 id, days from 40 back to tomorrow, known command names); anything else is a 400. `app_reports` is the same per day and install, with the number of opens instead of runs and commands, and is summed into the `app.*` metrics the same way. The app sends its day so far the same day and the rest later (since 0.2.4), so a day's row keeps the larger `opens` of its reports and `received_at` holds only the date. Each collection recomputes `app.retained` for the cohorts whose installs or returns fall in the last 14 days. To fill it for every cohort (first run, or after a change):

```sh
npx wrangler@4 d1 execute quiet-md-stats --remote --file retention-backfill.sql
```

`downloads_daily` sums `cdn.downloads` and `github.downloads` per day, platform and channel (`cdn`, `update`, `github`). `runs` logs every collection with its row count or error.

```sh
npx wrangler@4 d1 execute quiet-md-stats --remote --command "SELECT * FROM downloads_daily ORDER BY day DESC LIMIT 20"
npx wrangler@4 d1 execute quiet-md-stats --remote --command "SELECT * FROM runs ORDER BY id DESC LIMIT 10"
```

`POST telemetry.quiet.md/v1/off` takes the one count the app sends when Anonymous usage statistics or Check for updates automatically is turned off (`src/usage.rs` `switched_off`; docs/design/TELEMETRY.md, section 12). It is added straight to the day's total in `switch_off`: no id, no row per copy; a body with any other field is a 400. Apply migration 0006 before deploying the worker that serves it.

## Own counts

Cloudflare's analytics answer busy days from a sample and forget them after a month, so since 2026-12-30 what matters is counted as it arrives, straight into `metrics` (source `own`, `src/own.js`): never sampled, current to the second, kept as long as we like.

- `quiet-md-count` (`src/count.js`, `wrangler.count.jsonc`) has routes on `download.quiet.md` for the active pings and the packages only. It answers a ping itself, and passes a download on untouched and counts it after. A failure in it, or the plan's daily requests used up, leaves downloads as they were without it: `passThroughOnException`, and routes set to fail open. Deploy it with `./deploy-count.sh`, never with `wrangler deploy` alone, which may put the routes back to an error page. To take it out, delete its routes.
- `quiet.md`'s own worker (`site/src/index.js`) counts the home page.

No IP is stored: to count a device once a day, a hash of day, address and browser stays in the edge cache until midnight UTC, per data centre.

The analytics-based `active.*`, `daily.downloads` and `site.*` go on beside them; the dashboard still shows those. Compare a week or two before switching over:

```sh
npx wrangler@4 d1 execute quiet-md-stats --remote --command "SELECT day, metric, SUM(value) AS n FROM metrics WHERE metric IN ('own.active_daily','active.daily','own.downloads','cdn.downloads','own.site_pageviews','site.pageviews') GROUP BY day, metric ORDER BY day DESC, metric LIMIT 60"
```

`node --test test.mjs` runs the tests.

## Active users

Counted the way Brave counts its browsers, with no id at all. From 0.2.13 the app (`src/update.rs` `active_ping`) remembers only the UTC day of its last ping. When it reads the update policy (at launch and hourly, whether or not automatic updates are on) on a new day, it first asks for `download.quiet.md/latest/a/<platform>/<flags>/policy.json`, where `flags` holds `d` (first today), `w` (first this ISO week) and `m` (first this month). `quiet-md-count` answers it with a 200 (Own counts). Until 2026-12-30 a URL Rewrite Rule ("active ping", now disabled: it runs before the worker and hides the path from it) served the plain `/latest/policy.json`, a 404, which the curl of macOS reports as a broken transfer, so Macs pinged every hour and `active.*` is far too high for them before that day. Cloudflare's analytics keep the path as requested, flags included (paths are used because the free plan's analytics have no query string). Any answer below 500 counts, 404 included (`latest/policy.json` only exists while an update is required); a ping that got no answer is sent again an hour later, never twice for the same day.

Each collection counts those requests (raw, not distinct IPs: many copies share an address) into `active.daily`, `active.weekly` and `active.monthly` per platform. Daily active is `active.daily` of a day; weekly active is `active.weekly` summed over Monday to Sunday; monthly active is `active.monthly` summed over the month. `active_daily` (migration 0005) gives all three per day, the week and month so far:

```sh
npx wrangler@4 d1 execute quiet-md-stats --remote --command "SELECT * FROM active_daily ORDER BY day DESC LIMIT 14"
```

The Macs' `active.*` from before 2026-12-30 (each one counted again every hour) are kept as `active_bad.*`, out of every chart and view: what they should have been can't be worked out. Mac daily numbers start on 2026-12-30, weekly ones with the week of 2026-12-28, monthly ones with January 2027; Windows and Linux are right from the start.

A week or month that started before the copies updated to 0.2.13 is undercounted; the numbers settle from the first whole week and month after most copies have it.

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
npx wrangler@4 d1 migrations apply quiet-md-stats --remote   # schema changes: add a file to migrations/ (0002: cli_reports, 0003: app_reports, 0004: crash reports, 0005: the active_daily view, 0006: switch_off)
npx wrangler@4 secret put CF_API_TOKEN                       # API token: Zone › Analytics › Read on quiet.md
npx wrangler@4 secret put GITHUB_TOKEN                       # optional: any token, for GitHub's higher rate limit
npx wrangler@4 deploy                                        # also attaches telemetry.quiet.md
```

Each run fills in every Cloudflare day since the last successful one, up to `MAX_DAYS` (3) per run. After a longer gap, or for the first fill, run the same collector from a machine:

```sh
CF_API_TOKEN=<token with Analytics Read and D1 Edit> node backfill.mjs [days]
```

Cloudflare only answers for the last 30 days; anything older that was missed is gone.

// What a small commit costs in rows written and rows read (history-and-sync.md §1.3): rows are
// what Durable Objects' SQLite bills, so a statement that starts writing or scanning on every
// request shows here first.
import { describe, expect, it } from "vitest";
import { encodeBatch, P } from "../shared/api";
import { encodeCommit, encodeTree, objectSha } from "../shared/objects";
import { accountStub, age, call, commit, DAY, drain, enc, gcDone, inDO, libraryStub, move, newLibrary, put, signIn, userOf } from "./helpers";

/** Counts the rows each statement of the object `o` writes, by statement. */
function counted(o: any, tally: Map<string, number>) {
  const sql = o.sql ?? o.ctx.storage.sql;
  const exec = sql.exec.bind(sql);
  sql.exec = (q: string, ...a: unknown[]) => {
    const c = exec(q, ...a);
    if (c.rowsWritten) { const k = q.replace(/\s+/g, " ").slice(0, 60); tally.set(k, (tally.get(k) ?? 0) + c.rowsWritten); }
    return c;
  };
  // An alarm is a write too (a row of the object's own).
  const storage = o.ctx?.storage ?? o.state?.storage;
  if (storage) { const set = storage.setAlarm.bind(storage); storage.setAlarm = (at: number) => { tally.set("setAlarm", (tally.get("setAlarm") ?? 0) + 1); return set(at); }; }
}

/** Captures every SQL cursor of `o` so `rowsRead` can be tallied after each cursor finishes. */
function countedReads(o: any, log: { q: string; c: SqlStorageCursor<any> }[]) {
  const sql = o.sql ?? o.ctx.storage.sql;
  const exec = sql.exec.bind(sql);
  sql.exec = (q: string, ...a: unknown[]) => {
    const c = exec(q, ...a);
    log.push({ q: q.replace(/\s+/g, " ").slice(0, 80), c });
    return c;
  };
}

function summarizeReads(log: { q: string; c: SqlStorageCursor<any> }[]) {
  const by = new Map<string, number>();
  let total = 0;
  for (const { q, c } of log) {
    const n = c.rowsRead;
    if (n) { by.set(q, (by.get(q) ?? 0) + n); total += n; }
  }
  return { total, by };
}

describe("rows written", () => {
  it("a one-file edit, as the app pushes it (missing, upload, head), writes at most 18 rows in the objects, the history index's included (in D1 only the libraries row)", async () => {
    const t = await signIn("rows@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t);
    let parent = await commit(t, { "a.md": "a", "b.md": "b" }, null);
    await move(t, lib, null, parent);
    const tally = new Map<string, number>();
    await inDO(accountStub(user), (o) => counted(o, tally));
    await inDO(libraryStub(lib), (o) => counted(o, tally));
    const n = 10, other = await objectSha("blob", enc.encode("b"));
    for (let i = 0; i < n; i++) {
      const b = enc.encode(`edit ${i}`), bs = await objectSha("blob", b);
      const tr = encodeTree([{ name: "a.md", kind: "file", sha: bs, size: b.length }, { name: "b.md", kind: "file", sha: other, size: 1 }]), ts = await objectSha("tree", tr);
      const c = encodeCommit({ v: 1, tree: ts, parent, device: "d", device_name: "Mac", time: 1764000000000 + i, message: "m", enc: "none", format: 6, app: "test" }), cs = await objectSha("commit", c);
      expect((await call(t, "POST", "/v1/objects/missing", { shas: [bs, ts, cs] })).status).toBe(200);
      expect((await call(t, "POST", "/v1/objects/upload", encodeBatch([[bs, "blob", b], [ts, "tree", tr], [cs, "commit", c]]))).status).toBe(200);
      parent = (await move(t, lib, parent, cs)).commit;
    }
    const per = [...tally.values()].reduce((a, b) => a + b, 0) / n;
    // Three new objects (a row and two index entries each: 9), updating meta['used'] in place (1),
    // marking them committed (3), the log's row and its two indexes (log_commit, log_at: 3), and
    // the file_versions row (1): 17. The rate limit and the collection's flag write once, not per request.
    expect(per, JSON.stringify([...tally])).toBeLessThanOrEqual(18);
  });
});

describe("rows read", () => {
  it("a one-file edit's rows_read does not grow linearly with existing objects or historical log rows", async () => {
    const t = await signIn("rows-read@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t);
    let parent = await commit(t, { "a.md": "a", "b.md": "b" }, null);
    await move(t, lib, null, parent);

    // Seed 500 historical objects and 500 old log rows outside the commit rate-limit window.
    const oldAt = Date.now() - Math.max(P.commit_window_seconds * 1000 * 2, 3_600_000);
    await inDO(accountStub(user), (o) => {
      const now = Date.now();
      for (let i = 0; i < 500; i++) {
        const sha = "a" + i.toString(16).padStart(63, "0");
        o.sql.exec("INSERT INTO objects (sha, kind, size, state, created) VALUES (?, 'blob', 1024, 1, ?)", sha, now);
      }
      // Simulate upgrading an existing account that already has objects and no cached `used` yet.
      o.sql.exec("DELETE FROM meta WHERE k = 'used'");
      if ("usedBytes" in o) o.usedBytes = null;
      // Trigger one-time migration backfill before measuring steady-state commits.
      o.used();
    });
    await inDO(libraryStub(lib), (o) => {
      const top = o.sql.exec("SELECT seq, commit_sha FROM log ORDER BY seq DESC LIMIT 1").one();
      // Keep the latest real commit at seq 502 so head/parent continuity stays intact,
      // and place 500 historical entries below it with old timestamps.
      o.sql.exec("DELETE FROM log WHERE seq = ?", top.seq);
      for (let i = 1; i <= 500; i++) {
        o.sql.exec(
          "INSERT INTO log (seq, commit_sha, parent, time, device_name, message, device, at, bytes, files) VALUES (?, ?, NULL, ?, 'Mac', 'old', 'd', ?, 10, 1)",
          i, "b" + i.toString(16).padStart(63, "0"), oldAt + i, oldAt + i,
        );
      }
      o.sql.exec(
        "INSERT INTO log (seq, commit_sha, parent, time, device_name, message, device, at, bytes, files) VALUES (?, ?, NULL, ?, 'Mac', 'm', 'd', ?, 2, 2)",
        501, top.commit_sha, oldAt + 501, oldAt + 501,
      );
    });

    const accLog: { q: string; c: SqlStorageCursor<any> }[] = [];
    const libLog: { q: string; c: SqlStorageCursor<any> }[] = [];
    await inDO(accountStub(user), (o) => countedReads(o, accLog));
    await inDO(libraryStub(lib), (o) => countedReads(o, libLog));

    const n = 10, other = await objectSha("blob", enc.encode("b"));
    for (let i = 0; i < n; i++) {
      const b = enc.encode(`small edit ${i}`), bs = await objectSha("blob", b);
      const tr = encodeTree([{ name: "a.md", kind: "file", sha: bs, size: b.length }, { name: "b.md", kind: "file", sha: other, size: 1 }]), ts = await objectSha("tree", tr);
      const c = encodeCommit({ v: 1, tree: ts, parent, device: "d", device_name: "Mac", time: 1764000000000 + i, message: "m", enc: "none", format: 6, app: "test" }), cs = await objectSha("commit", c);
      expect((await call(t, "POST", "/v1/objects/missing", { shas: [bs, ts, cs] })).status).toBe(200);
      expect((await call(t, "POST", "/v1/objects/upload", encodeBatch([[bs, "blob", b], [ts, "tree", tr], [cs, "commit", c]]))).status).toBe(200);
      parent = (await move(t, lib, parent, cs)).commit;
    }

    const acc = summarizeReads(accLog);
    const libSummary = summarizeReads(libLog);
    const accPer = acc.total / n;
    const libPer = libSummary.total / n;

    // Without incremental `used` and `log(at)` index, each commit scans all 500+ objects and 500+ log rows.
    expect(accPer, `account rowsRead/commit=${accPer} ${JSON.stringify([...acc.by])}`).toBeLessThan(50);
    expect(libPer, `library rowsRead/commit=${libPer} ${JSON.stringify([...libSummary.by])}`).toBeLessThan(50);

    // Verify query plan uses the covering `log_at` index for the hot rate-limit window query in `move()`.
    const movePlan = await inDO(libraryStub(lib), (o) =>
      o.sql.exec("EXPLAIN QUERY PLAN SELECT COUNT(*) AS n, MIN(at) AS first FROM log WHERE at > ?", Date.now() - 60_000).toArray().map((r: any) => String(r.detail)).join(" | ")
    );
    expect(movePlan).toMatch(/USING COVERING INDEX log_at/i);

    // Also verify `cuts()` returns the exact boundary between historical rows and the 10 new commits.
    const cuts = await inDO(libraryStub(lib), (o) => o.cuts([Date.now() - 60_000]));
    expect(cuts).toEqual([{ b: 501, r: 502 }]);
  });

  it("maintains incremental Account.used() accurately across reserve/release, putSmall replace, accept, restoreCommit, migration, and GC reconciliation", async () => {
    const t = await signIn("used-counter@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t);

    const exactSum = () => inDO(accountStub(user), (o) => o.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM objects").one().n as number);
    const reportedUsed = () => inDO(accountStub(user), (o) => o.used() as number);

    // 1. reserve + release (rollback)
    const rSha = "1".repeat(64);
    expect(await inDO(accountStub(user), (o) => o.reserve(rSha, 12_345))).toBe(true);
    expect(await reportedUsed()).toBe(await exactSum());
    expect(await reportedUsed()).toBe(12_345);
    await inDO(accountStub(user), (o) => o.release(rSha));
    expect(await reportedUsed()).toBe(0);
    expect(await reportedUsed()).toBe(await exactSum());
    // Idempotent release of absent object stays 0 (never negative)
    await inDO(accountStub(user), (o) => o.release(rSha));
    expect(await reportedUsed()).toBe(0);

    // 2. reserve(state=0) then putSmall replacing it (must not double-count)
    const b1 = enc.encode("replaced-small-blob"), s1 = await objectSha("blob", b1);
    expect(await inDO(accountStub(user), (o) => o.reserve(s1, b1.length))).toBe(true);
    expect(await inDO(accountStub(user), (o) => o.putSmall(s1, "blob", b1.slice().buffer as ArrayBuffer))).toBe(true);
    expect(await reportedUsed()).toBe(await exactSum());
    expect(await reportedUsed()).toBe(b1.length);

    // 3. Normal commits + batch accept + restoreCommit
    const c1 = await commit(t, { "a.md": "v1 content" }, null);
    await move(t, lib, null, c1);
    const c2 = await commit(t, { "a.md": "v2 much longer content" }, c1);
    await move(t, lib, c1, c2);
    expect(await reportedUsed()).toBe(await exactSum());

    const res = await call(t, "POST", `/v1/libraries/${lib}/restore`, { commit: c1 });
    expect(res.status).toBe(200);
    expect(await reportedUsed()).toBe(await exactSum());

    // 4. Cold-start migration: drop meta['used'] and clear in-memory cache; first read backfills, next cold read uses meta (1 row read)
    const expectedBeforeMig = await exactSum();
    await inDO(accountStub(user), (o) => {
      o.sql.exec("DELETE FROM meta WHERE k = 'used'");
      o.usedBytes = null;
    });
    expect(await reportedUsed()).toBe(expectedBeforeMig);
    // Simulate DO eviction (clear in-memory cache, keep meta['used']) and verify O(1) read from meta
    const coldReads = await inDO(accountStub(user), (o) => {
      o.usedBytes = null;
      const log: { q: string; c: SqlStorageCursor<any> }[] = [];
      countedReads(o, log);
      const val = o.used();
      return { val, reads: summarizeReads(log).total };
    });
    expect(coldReads.val).toBe(expectedBeforeMig);
    expect(coldReads.reads).toBeLessThanOrEqual(2);

    // 5. Migration on write-first (no meta['used'], first op is reserve/release -> no double counting)
    const wfSha = "2".repeat(64);
    await inDO(accountStub(user), (o) => {
      o.sql.exec("DELETE FROM meta WHERE k = 'used'");
      o.usedBytes = null;
      o.reserve(wfSha, 4096);
    });
    expect(await reportedUsed()).toBe(await exactSum());
    await inDO(accountStub(user), (o) => {
      o.sql.exec("DELETE FROM meta WHERE k = 'used'");
      o.usedBytes = null;
      o.release(wfSha);
    });
    expect(await reportedUsed()).toBe(await exactSum());

    // 6. GC sweep + periodic reconciliation heals drift
    const stray = await put(t, "blob", enc.encode("stray object to sweep"));
    expect(stray).toBeTruthy();
    await inDO(accountStub(user), (o) => {
      o.set("used", 999_999_999);
      o.usedBytes = 999_999_999;
    });
    await age(user, 8 * DAY);
    await drain(user, gcDone);
    expect(await reportedUsed()).toBe(await exactSum());
  });
});

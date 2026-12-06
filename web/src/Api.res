// Klien HTTP API server Rust. Semua logika filter dan statistik ada di
// server; modul ini hanya mendekode JSON menjadi tipe yang aman.

type outcome = Blocked | Allowed | Excepted | Failed

type counters = {total: float, blocked: float, allowed: float, excepted: float, failed: float, cached: float}
type listInfo = {path: string, rules: int}
type summary = {
  version: string,
  startedAt: float,
  now: float,
  listen: string,
  upstream: string,
  blockMode: string,
  rules: int,
  lists: array<listInfo>,
  loadedAt: float,
  loadMs: float,
  counters: counters,
  cacheSize: int,
  cacheEntries: int,
  customPath: option<string>,
}
type entry = {ts: float, domain: string, qtype: string, client: string, outcome: outcome, micros: float, cached: bool}
type bucket = {minute: float, total: float, blocked: float}
type timeline = {buckets: array<bucket>, peak: float, sum: float, axisMax: float}
type ranked = {name: string, count: float}
type top = {blocked: array<ranked>, allowed: array<ranked>, clients: array<ranked>}
type verdict = VBlocked | VAllowed | VExcepted | VInvalid
type explained = {input: string, domain: option<string>, verdict: verdict, rule: option<string>}
type testResult = {blockRules: int, allowRules: int, uniqueRules: int, results: array<explained>}
type customRule = {domain: string, allow: bool}
type rules = {path: option<string>, list: array<customRule>}

module D = {
  let obj = (j: JSON.t): dict<JSON.t> =>
    switch j {
    | Object(d) => d
    | _ => Dict.make()
    }
  let get = (d, k) => d->Dict.get(k)->Option.getOr(JSON.Null)
  let str = (d, k) =>
    switch get(d, k) {
    | String(s) => s
    | _ => ""
    }
  let opt = (d, k) =>
    switch get(d, k) {
    | String(s) => Some(s)
    | _ => None
    }
  let num = (d, k) =>
    switch get(d, k) {
    | Number(n) => n
    | _ => 0.
    }
  let int = (d, k) => num(d, k)->Float.toInt
  let bool = (d, k) => get(d, k) == Boolean(true)
  let arr = (d, k, f) =>
    switch get(d, k) {
    | Array(a) => a->Array.map(x => f(obj(x)))
    | _ => []
    }
  let list = (j, f) =>
    switch j {
    | JSON.Array(a) => a->Array.map(x => f(obj(x)))
    | _ => []
    }
}

let outcome = s =>
  switch s {
  | "blocked" => Blocked
  | "exception" => Excepted
  | "failed" => Failed
  | _ => Allowed
  }

let outcomeKey = o =>
  switch o {
  | Blocked => "blocked"
  | Allowed => "allowed"
  | Excepted => "exception"
  | Failed => "failed"
  }

let summary = j => {
  let d = D.obj(j)
  let c = D.obj(D.get(d, "counters"))
  {
    version: D.str(d, "version"),
    startedAt: D.num(d, "started_at"),
    now: D.num(d, "now"),
    listen: D.str(d, "listen"),
    upstream: D.str(d, "upstream"),
    blockMode: D.str(d, "block_mode"),
    rules: D.int(d, "rules"),
    lists: d->D.arr("lists", l => {path: D.str(l, "path"), rules: D.int(l, "rules")}),
    loadedAt: D.num(d, "loaded_at"),
    loadMs: D.num(d, "load_ms"),
    counters: {
      total: D.num(c, "total"),
      blocked: D.num(c, "blocked"),
      allowed: D.num(c, "allowed"),
      excepted: D.num(c, "exception"),
      failed: D.num(c, "failed"),
      cached: D.num(c, "cached"),
    },
    cacheSize: D.int(d, "cache_size"),
    cacheEntries: D.int(d, "cache_entries"),
    customPath: D.opt(d, "custom_path"),
  }
}

let entry = d => {
  ts: D.num(d, "ts"),
  domain: D.str(d, "domain"),
  qtype: D.str(d, "qtype"),
  client: D.str(d, "client"),
  outcome: D.str(d, "outcome")->outcome,
  micros: D.num(d, "micros"),
  cached: D.bool(d, "cached"),
}

let timeline = j => {
  let d = D.obj(j)
  {
    buckets: d->D.arr("buckets", b => {
      minute: D.num(b, "minute"),
      total: D.num(b, "total"),
      blocked: D.num(b, "blocked"),
    }),
    peak: D.num(d, "peak"),
    sum: D.num(d, "sum"),
    axisMax: D.num(d, "axis_max"),
  }
}

let top = j => {
  let d = D.obj(j)
  let rank = k => d->D.arr(k, r => {name: D.str(r, "name"), count: D.num(r, "count")})
  {blocked: rank("blocked"), allowed: rank("allowed"), clients: rank("clients")}
}

let explained = d => {
  input: D.str(d, "input"),
  domain: D.opt(d, "domain"),
  verdict: switch D.str(d, "verdict") {
  | "blocked" => VBlocked
  | "exception" => VExcepted
  | "invalid" => VInvalid
  | _ => VAllowed
  },
  rule: D.opt(d, "rule"),
}

let testResult = j => {
  let d = D.obj(j)
  {
    blockRules: D.int(d, "block_rules"),
    allowRules: D.int(d, "allow_rules"),
    uniqueRules: D.int(d, "unique_rules"),
    results: d->D.arr("results", explained),
  }
}

let rules = j => {
  let d = D.obj(j)
  {
    path: D.opt(d, "path"),
    list: d->D.arr("rules", r => {domain: D.str(r, "domain"), allow: D.str(r, "action") == "allow"}),
  }
}

// --- HTTP -------------------------------------------------------------------

type response
@val external fetch: (string, {..}) => promise<response> = "fetch"
@get external ok: response => bool = "ok"
@send external json: response => promise<JSON.t> = "json"
@val external encode: string => string = "encodeURIComponent"

let send = async (~method="GET", ~body=?, path, decode) =>
  try {
    let res = await fetch(
      "/api" ++ path,
      {
        "method": method,
        "headers": {"content-type": "application/json"},
        "body": body->Option.map(b => JSON.stringify(JSON.Object(Dict.fromArray(b)))),
      },
    )
    let data = await res->json
    res->ok ? Ok(decode(data)) : Error(D.obj(data)->D.str("error"))
  } catch {
  | _ => Error("Server tidak terjangkau.")
  }

let getSummary = () => send("/summary", summary)
let getTimeline = () => send("/timeline", timeline)
let getTop = () => send("/top?n=8", top)
let getRules = () => send("/rules", rules)
let reload = () => send(~method="POST", "/reload", summary)
let check = domain => send("/check?domain=" ++ encode(domain), j => explained(D.obj(j)))

let getQueries = (~outcome, ~search) => {
  let filter = outcome->Option.mapOr("", o => "&outcome=" ++ outcomeKey(o))
  let q = search == "" ? "" : "&q=" ++ encode(search)
  send(`/queries?limit=200${filter}${q}`, D.list(_, entry))
}

let setRule = (domain, ~allow) =>
  send(
    ~method="POST",
    ~body=[("domain", JSON.String(domain)), ("action", JSON.String(allow ? "allow" : "block"))],
    "/rules",
    rules,
  )

let dropRule = domain => send(~method="DELETE", "/rules?domain=" ++ encode(domain), rules)

let test = (rules, domains) =>
  send(
    ~method="POST",
    ~body=[("rules", JSON.String(rules)), ("domains", JSON.Array(domains->Array.map(d => JSON.String(d))))],
    "/test",
    testResult,
  )

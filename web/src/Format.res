// Format angka dan waktu dalam lokal Indonesia.

@send external locale: (float, string, {..}) => string = "toLocaleString"
@send external timeOf: (Date.t, string, {..}) => string = "toLocaleTimeString"

let num = n => n->locale("id-ID", {"maximumFractionDigits": 0})
let int = n => n->Int.toFloat->num
let dec = (n, d) => n->locale("id-ID", {"minimumFractionDigits": d, "maximumFractionDigits": d})
let ratio = (part, whole) => whole <= 0. ? 0. : part /. whole
let pct = (part, whole) => dec(ratio(part, whole) *. 100., 1) ++ "%"

let compact = n =>
  if n >= 1e6 {
    dec(n /. 1e6, 1) ++ " jt"
  } else if n >= 1e4 {
    dec(n /. 1e3, 1) ++ " rb"
  } else {
    num(n)
  }

let duration = ms => {
  let s = Float.toInt(ms /. 1000.)
  let i = Int.toString
  switch (s / 86400, mod(s, 86400) / 3600, mod(s, 3600) / 60, mod(s, 60)) {
  | (d, h, _, _) if d > 0 => `${i(d)} hari ${i(h)} jam`
  | (_, h, m, _) if h > 0 => `${i(h)} jam ${i(m)} mnt`
  | (_, _, m, s) if m > 0 => `${i(m)} mnt ${i(s)} dtk`
  | (_, _, _, s) => `${i(s)} dtk`
  }
}

let ago = (ts, ~now) => now -. ts < 5000. ? "barusan" : duration(now -. ts) ++ " lalu"
let clock = ts => Date.fromTime(ts)->timeOf("id-ID", {"hour12": false})
let hm = ts => Date.fromTime(ts)->timeOf("id-ID", {"hour": "2-digit", "minute": "2-digit", "hour12": false})
let latency = us => us < 1000. ? dec(us /. 1000., 2) ++ " ms" : num(us /. 1000.) ++ " ms"
let blockMode = m => m == "null" ? "0.0.0.0 / ::" : "NXDOMAIN"
let fileName = p => p->String.replaceAll("\\", "/")->String.split("/")->Array.at(-1)->Option.getOr(p)

// Bagian atas: judul besar, cincin rasio, dan kartu angka.
open Ui

module Ring = {
  @react.component
  let make = (~ratio) => {
    let circ = 2. *. Math.Constants.pi *. 52.
    <div className="relative grid size-44 shrink-0 place-items-center">
      <svg viewBox="0 0 120 120" className="absolute inset-0 -rotate-90" ariaHidden=true>
        <circle cx="60" cy="60" r="52" fill="none" stroke="var(--color-line)" strokeWidth="8" />
        <circle
          cx="60"
          cy="60"
          r="52"
          fill="none"
          stroke="var(--color-block)"
          strokeWidth="8"
          strokeLinecap="round"
          strokeDasharray={`${Float.toString(circ *. ratio)} ${Float.toString(circ)}`}
          className="transition-[stroke-dasharray] duration-700"
        />
      </svg>
      <div className="text-center">
        <div className={"text-3xl font-semibold " ++ mono}> {s(Format.dec(ratio *. 100., 1) ++ "%")} </div>
        <div className="mt-0.5 text-[11px] font-medium uppercase tracking-[0.14em] text-muted"> {s("rasio tolak")} </div>
      </div>
    </div>
  }
}

module Hero = {
  @react.component
  let make = (~sm: Api.summary) => {
    let c = sm.counters
    let empty = c.total == 0.
    <section className="grid items-center gap-10 pt-14 pb-10 lg:grid-cols-[minmax(0,1fr)_auto]">
      <div>
        <p className="inline-flex items-center gap-2 rounded-full border border-line bg-panel/70 px-3 py-1 text-xs font-medium text-muted">
          <span className="size-1.5 rounded-full bg-block" />
          {s(`Gerbang DNS · ${Format.duration(sm.now -. sm.startedAt)} tanpa henti`)}
        </p>
        <h1 className="mt-5 text-4xl font-semibold tracking-tight text-balance sm:text-6xl">
          {empty
            ? s("Gerbang terpasang.")
            : <>
                <span className={"text-block " ++ mono}> {s(Format.num(c.blocked))} </span>
                {s(" query ditolak.")}
              </>}
          <br />
          <span className="text-muted">
            {s(empty ? "Belum ada yang lewat." : "Tidak satu pun sampai ke perangkat.")}
          </span>
        </h1>
        <p className="mt-5 max-w-xl text-base text-pretty text-muted">
          {s(
            empty
              ? `Arahkan DNS perangkat ke ${sm.listen}. Setiap query tercatat di sini. Iklan dan pelacak ditolak di pintu.`
              : `${Format.pct(c.blocked, c.total)} dari ${Format.num(c.total)} query DNS berhenti di gerbang. Sisanya diteruskan ke upstream tanpa diubah.`,
          )}
        </p>
        <dl className="mt-8 grid max-w-2xl grid-cols-2 gap-x-8 gap-y-4 sm:grid-cols-4">
          {[
            ("Mendengar", sm.listen),
            ("Upstream", sm.upstream),
            ("Jawaban blokir", Format.blockMode(sm.blockMode)),
            ("Aturan", Format.int(sm.rules)),
          ]
          ->Array.map(((k, v)) =>
            <div key=k className="min-w-0">
              <dt className="text-[11px] font-medium uppercase tracking-[0.14em] text-faint"> {s(k)} </dt>
              <dd className={"mt-1 truncate text-sm " ++ mono}> {s(v)} </dd>
            </div>
          )
          ->React.array}
        </dl>
      </div>
      <Ring ratio={Format.ratio(c.blocked, c.total)} />
    </section>
  }
}

module Tiles = {
  @react.component
  let make = (~sm: Api.summary) => {
    let c = sm.counters
    let share = n => Format.pct(n, c.total) ++ " dari total"
    let cacheNote =
      sm.cacheSize == 0
        ? "cache mati"
        : `${Format.pct(c.cached, c.allowed +. c.excepted)} hit · ${Format.int(sm.cacheEntries)} entri`
    <section className="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-6">
      {[
        ("Query masuk", c.total, `sejak ${Format.duration(sm.now -. sm.startedAt)} lalu`, Icon.activity, "bg-fg", "text-muted"),
        ("Ditolak", c.blocked, share(c.blocked), Icon.ban, "bg-block", "text-block"),
        ("Diteruskan", c.allowed +. c.excepted, `${Format.num(c.excepted)} lewat pengecualian`, Icon.arrow, "bg-pass", "text-pass"),
        ("Dari cache", c.cached, cacheNote, Icon.bolt, "bg-except", "text-except"),
        ("Gagal", c.failed, c.failed > 0. ? "upstream tidak menjawab" : "upstream sehat", Icon.alert, "bg-warn", "text-warn"),
        ("Aturan aktif", sm.rules->Int.toFloat, `${Int.toString(sm.lists->Array.length)} daftar · ${Format.num(sm.loadMs)} ms`, Icon.shield, "bg-muted", "text-muted"),
      ]
      ->Array.map(((label, value, note, icon, bar, tint)) =>
        <div key=label className="relative overflow-hidden rounded-2xl border border-line bg-panel/85 p-4 transition hover:border-faint/60">
          <div className={"absolute inset-x-0 top-0 h-px opacity-70 " ++ bar} />
          <div className="flex items-center justify-between text-xs font-medium text-muted">
            {s(label)}
            <span className=tint> <Icon d=icon /> </span>
          </div>
          <div className={"mt-3 text-2xl font-semibold " ++ mono}> {s(Format.compact(value))} </div>
          <div className="mt-1 truncate text-xs text-faint"> {s(note)} </div>
        </div>
      )
      ->React.array}
    </section>
  }
}

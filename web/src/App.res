open Ui

@val @scope(("navigator", "clipboard")) external copyText: string => promise<unit> = "writeText"
@val @scope("document") external byId: string => Nullable.t<{..}> = "getElementById"

let command = "cargo run -p sinkhole -- --list lists/example.txt"

module Header = {
  @react.component
  let make = (~sm: option<Api.summary>, ~online, ~paused, ~onPause) =>
    <header className="sticky top-0 z-30 border-b border-line/70 bg-ink/75 backdrop-blur-xl">
      <div className="mx-auto flex h-16 max-w-7xl items-center gap-4 px-5">
        <a href="/" className="flex items-center gap-2.5">
          <span className="grid size-8 place-items-center rounded-lg bg-block text-ink shadow-[0_0_28px_-6px_var(--color-block)]">
            <Icon d=Icon.shield className="size-[18px]" />
          </span>
          <span className="text-[15px] font-semibold tracking-tight"> {s("Gatekeeper")} </span>
          {sm->Option.mapOr(React.null, sm =>
            <span className="hidden rounded-md border border-line px-1.5 py-0.5 font-mono text-[10px] text-muted sm:inline">
              {s("v" ++ sm.version)}
            </span>
          )}
        </a>
        <nav className="ml-6 hidden items-center gap-5 text-[13px] text-muted md:flex">
          {[("lalu-lintas", "Lalu lintas"), ("log", "Log"), ("daftar", "Daftar"), ("uji", "Uji aturan")]
          ->Array.map(((id, label)) => <a key=id className="hover:text-fg" href={"#" ++ id}> {s(label)} </a>)
          ->React.array}
        </nav>
        <div className="ml-auto flex items-center gap-3">
          <span
            className={"hidden items-center gap-2 rounded-full border px-3 py-1 text-xs font-medium sm:inline-flex " ++ (
              online ? "border-ok/30 bg-ok/10 text-ok" : "border-block/30 bg-block/10 text-block"
            )}>
            <span className={"size-2 rounded-full bg-current " ++ (online ? "animate-pulse" : "")} />
            {s(online ? "Aktif" : "Terputus")}
            {switch sm {
            | Some(sm) if online => <span className={"text-ok/70 " ++ mono}> {s(sm.listen)} </span>
            | _ => React.null
            }}
          </span>
          <button className=btn onClick={_ => onPause()}>
            <Icon d={paused ? Icon.play : Icon.pause} className="size-3.5" />
            {s(paused ? "Lanjutkan" : "Jeda")}
          </button>
        </div>
      </div>
    </header>
}

module Offline = {
  @react.component
  let make = (~error) => {
    let (copied, setCopied) = React.useState(() => false)
    <section className="mx-auto max-w-2xl pt-24 pb-16 text-center">
      <span className="mx-auto grid size-14 place-items-center rounded-2xl border border-block/30 bg-block/10 text-block">
        <Icon d=Icon.server className="size-6" />
      </span>
      <h1 className="mt-6 text-4xl font-semibold tracking-tight sm:text-5xl"> {s("Gerbang tertutup.")} </h1>
      <p className="mt-4 text-muted"> {s(error ++ " Jalankan server dari akar repo. Dashboard tersambung otomatis.")} </p>
      <div className="mx-auto mt-8 flex max-w-xl items-center gap-3 rounded-xl border border-line bg-panel px-4 py-3 text-left">
        <code className="min-w-0 flex-1 truncate font-mono text-[13px]"> {s(command)} </code>
        <button
          className=btn
          onClick={_ => copyText(command)->Promise.thenResolve(() => setCopied(_ => true))->Promise.catch(_ => Promise.resolve())->ignore}>
          {s(copied ? "Tersalin" : "Salin")}
        </button>
      </div>
      <p className="mt-4 text-xs text-faint"> {s("Mencoba lagi setiap 2 detik.")} </p>
    </section>
  }
}

@react.component
let make = () => {
  let (paused, setPaused) = React.useState(() => false)
  let (picked, setPicked) = React.useState(() => None)
  let (fresh, setFresh) = React.useState((): option<Api.summary> => None)
  let (rules, setRules) = React.useState((): option<Api.rules> => None)
  let tick = Hooks.useTick(~every=2000, ~paused)
  let key = Int.toString(tick)

  let summary = Hooks.useRemote(Api.getSummary, key)
  let timeline = Hooks.useRemote(Api.getTimeline, key)
  let top = Hooks.useRemote(Api.getTop, key)
  let polledRules = Hooks.useRemote(Api.getRules, "rules")

  let current = switch (fresh, summary.data) {
  | (Some(f), Some(p)) => Some(f.now > p.now ? f : p)
  | (f, p) => f->Option.orElse(p)
  }
  let rules = rules->Option.orElse(polledRules.data)
  let online = summary.error == None && current != None
  let onRules = r => {
    setRules(_ => Some(r))
    Api.getSummary()->Promise.thenResolve(r => r->Result.forEach(sm => setFresh(_ => Some(sm))))->ignore
  }

  let pick = domain => {
    setPicked(prev => Some((domain, prev->Option.mapOr(1, ((_, n)) => n + 1))))
    byId("cek-domain")
    ->Nullable.toOption
    ->Option.forEach(el => el["scrollIntoView"]({"behavior": "smooth", "block": "center"}))
  }

  <div className="flex min-h-screen flex-col">
    <Header sm=current online paused onPause={() => setPaused(p => !p)} />
    <main className="mx-auto w-full max-w-7xl flex-1 px-5 pb-20">
      {switch (current, summary.error) {
      | (None, Some(error)) => <Offline error />
      | (None, None) => <p className="pt-40 text-center text-sm text-faint"> {s("Menghubungi server…")} </p>
      | (Some(sm), _) =>
        let t = top.data->Option.getOr({Api.blocked: [], allowed: [], clients: []})
        let custom = rules->Option.mapOr([], r => r.list)
        <>
          {online
            ? React.null
            : <div className="mt-6 flex items-center gap-2 rounded-xl border border-block/30 bg-block/10 px-4 py-2.5 text-sm text-block">
                <Icon d=Icon.alert />
                {s("Koneksi ke server putus. Data di bawah adalah data terakhir.")}
              </div>}
          <Overview.Hero sm />
          <Overview.Tiles sm />
          <div id="lalu-lintas" className="mt-5 scroll-mt-24">
            <Card
              title="Lalu lintas"
              subtitle="Query per menit. Arahkan kursor ke batang untuk rinciannya."
              icon=Icon.activity
              action={<Timeline.Legend />}>
              {timeline.data->Option.mapOr(<Empty text="Memuat…" />, data => <Timeline data />)}
            </Card>
          </div>
          <div id="log" className="mt-5 grid scroll-mt-24 gap-5 lg:grid-cols-[minmax(0,1fr)_380px]">
            <QueryLog tick now=sm.now onPick=pick />
            <div className="space-y-5">
              <DomainCheck picked blockMode=sm.blockMode custom onRules />
              <TopList title="Paling sering ditolak" subtitle="Domain yang paling keras mengetuk." icon=Icon.ban items=t.blocked tone="bg-block" onPick=pick />
            </div>
          </div>
          <div className="mt-5 grid gap-5 lg:grid-cols-2">
            <TopList title="Paling sering diminta" subtitle="Domain yang lolos, urut jumlah query." icon=Icon.arrow items=t.allowed tone="bg-pass" onPick=pick />
            <TopList title="Klien teraktif" subtitle="Perangkat dengan query terbanyak." icon=Icon.users items=t.clients tone="bg-fg" />
          </div>
          <div id="daftar" className="mt-5 scroll-mt-24">
            <Rules sm rules onSummary={f => setFresh(_ => Some(f))} onRules onPick=pick />
          </div>
          <div id="uji" className="mt-5 scroll-mt-24">
            <Playground />
          </div>
        </>
      }}
    </main>
    <footer className="border-t border-line/70">
      <div className="mx-auto flex max-w-7xl flex-wrap justify-between gap-3 px-5 py-6 text-xs text-faint">
        <span> {s("Gatekeeper — iklan dan pelacak berhenti di DNS.")} </span>
        <span> {s("Logika di Rust. Layar di ReScript.")} </span>
      </div>
    </footer>
  </div>
}

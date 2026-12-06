// Daftar blokir dari disk dan aturan kustom dari dashboard.
open Ui

@react.component
let make = (~sm: Api.summary, ~rules: option<Api.rules>, ~onSummary, ~onRules, ~onPick) => {
  let (note, setNote) = React.useState(() => None)
  let (busy, setBusy) = React.useState(() => false)
  let (domain, setDomain) = React.useState(() => "")
  let peak = sm.lists->Array.reduce(1, (m, l) => l.rules > m ? l.rules : m)->Int.toFloat
  let custom = rules->Option.mapOr([], r => r.list)

  let reload = _ => {
    setBusy(_ => true)
    Api.reload()
    ->Promise.thenResolve(r => {
      setBusy(_ => false)
      setNote(_ =>
        switch r {
        | Ok(fresh) =>
          onSummary(fresh)
          Some(Ok(`${Format.int(fresh.rules)} aturan aktif. Dimuat dalam ${Format.num(fresh.loadMs)} ms.`))
        | Error(e) => Some(Error(e))
        }
      )
    })
    ->ignore
  }

  let change = action =>
    action
    ->Promise.thenResolve(r =>
      switch r {
      | Ok(fresh) =>
        onRules(fresh)
        setDomain(_ => "")
        setNote(_ => None)
      | Error(e) => setNote(_ => Some(Error(e)))
      }
    )
    ->ignore

  let add = allow => change(Api.setRule(domain->String.trim, ~allow))

  <Card
    title="Daftar blokir"
    subtitle="File di disk plus aturan kustom. Perubahan berlaku seketika, tanpa restart."
    icon=Icon.file
    action={<button className=btn onClick=reload disabled=busy>
      <Icon d=Icon.refresh className={"size-3.5 " ++ (busy ? "animate-spin" : "")} />
      {s(busy ? "Memuat…" : "Muat ulang")}
    </button>}>
    <div className="grid gap-5 px-5 pt-4 pb-5 lg:grid-cols-2">
      <div>
        <ul className="divide-y divide-line/70 rounded-xl border border-line">
          {sm.lists
          ->Array.map(l =>
            <li key=l.path className="flex items-center gap-4 px-4 py-3">
              <Icon d=Icon.file className="size-4 shrink-0 text-faint" />
              <div className="min-w-0 flex-1">
                <div className="truncate font-mono text-[13px]" title=l.path> {s(Format.fileName(l.path))} </div>
                <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-line">
                  <div className="h-full rounded-full bg-block/80" style={{width: Float.toString(l.rules->Int.toFloat /. peak *. 100.) ++ "%"}} />
                </div>
              </div>
              <span className={"shrink-0 text-xs text-muted " ++ mono}> {s(Format.int(l.rules) ++ " aturan")} </span>
            </li>
          )
          ->React.array}
        </ul>
        <p className="mt-3 text-xs text-faint">
          {s(`Dimuat ${Format.ago(sm.loadedAt, ~now=sm.now)} · ${Format.int(sm.rules)} aturan unik`)}
        </p>
        {switch note {
        | Some(Ok(m)) => <p className="mt-2 text-xs text-ok"> {s(m)} </p>
        | Some(Error(e)) => <p className="mt-2 text-xs text-block"> {s(e)} </p>
        | None => React.null
        }}
      </div>
      <div>
        <form
          className="flex gap-2"
          onSubmit={e => {
            ReactEvent.Form.preventDefault(e)
            add(false)
          }}>
          <input
            className=input
            placeholder="domain.contoh"
            value=domain
            spellCheck=false
            onChange={e => setDomain(_ => ReactEvent.Form.target(e)["value"])}
          />
          <button type_="submit" className=btn disabled={domain->String.trim == ""}>
            <Icon d=Icon.ban className="size-3.5 text-block" />
            {s("Blokir")}
          </button>
          <button type_="button" className=btn disabled={domain->String.trim == ""} onClick={_ => add(true)}>
            <Icon d=Icon.check className="size-3.5 text-pass" />
            {s("Izinkan")}
          </button>
        </form>
        {custom == []
          ? <div className="mt-3 rounded-xl border border-dashed border-line px-4 py-6 text-center text-sm text-faint">
              {s("Belum ada aturan kustom.")}
            </div>
          : <ul className="mt-3 max-h-56 divide-y divide-line/70 overflow-auto rounded-xl border border-line">
              {custom
              ->Array.map(r =>
                <li key=r.domain className="flex items-center gap-3 px-3 py-2">
                  {r.allow ? <Badge tone="except" label="Izinkan" /> : <Badge tone="block" label="Blokir" />}
                  <button className="min-w-0 flex-1 truncate text-left font-mono text-[13px] hover:underline" onClick={_ => onPick(r.domain)}>
                    {s(r.domain)}
                  </button>
                  <button className="text-faint transition hover:text-block" title="Hapus" onClick={_ => change(Api.dropRule(r.domain))}>
                    <Icon d=Icon.x className="size-4" />
                  </button>
                </li>
              )
              ->React.array}
            </ul>}
        <p className="mt-3 text-xs text-faint">
          {s(
            switch rules->Option.flatMap(r => r.path) {
            | Some(p) => "Tersimpan di " ++ p
            | None => "Hanya di memori. Jalankan dengan --custom <file> agar tersimpan."
            },
          )}
        </p>
      </div>
    </div>
  </Card>
}

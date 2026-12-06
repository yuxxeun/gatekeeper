// Cek satu domain terhadap filter aktif, lalu blokir atau izinkan di tempat.
open Ui

type state = Idle | Busy | Done(Api.explained) | Broken(string)

@react.component
let make = (~picked: option<(string, int)>, ~blockMode, ~custom: array<Api.customRule>, ~onRules) => {
  let (value, setValue) = React.useState(() => "")
  let (state, setState) = React.useState(() => Idle)

  let run = domain => {
    let domain = domain->String.trim
    if domain != "" {
      setState(_ => Busy)
      Api.check(domain)
      ->Promise.thenResolve(r => setState(_ => r->Result.mapOr(Broken("Server tidak terjangkau."), x => Done(x))))
      ->ignore
    }
  }

  let apply = (domain, action) =>
    action
    ->Promise.thenResolve(r =>
      switch r {
      | Ok(rules) =>
        onRules(rules)
        run(domain)
      | Error(e) => setState(_ => Broken(e))
      }
    )
    ->ignore

  React.useEffect1(() => {
    picked->Option.forEach(((d, _)) => {
      setValue(_ => d)
      run(d)
    })
    None
  }, [picked->Option.mapOr(0, ((_, n)) => n)])

  <Card title="Cek domain" subtitle="Putusan filter, aturan pemicunya, dan tombol untuk mengubahnya." icon=Icon.search>
    <form
      className="px-5 pt-4 pb-5"
      onSubmit={e => {
        ReactEvent.Form.preventDefault(e)
        run(value)
      }}>
      <div className="flex gap-2">
        <input
          id="cek-domain"
          className=input
          placeholder="ads.example.com"
          value
          spellCheck=false
          autoComplete="off"
          onChange={e => setValue(_ => ReactEvent.Form.target(e)["value"])}
        />
        <button
          type_="submit"
          className="shrink-0 rounded-lg bg-block px-4 text-sm font-semibold text-ink transition hover:brightness-110 disabled:opacity-50"
          disabled={state == Busy || value->String.trim == ""}>
          {s("Cek")}
        </button>
      </div>
      {switch state {
      | Idle => React.null
      | Busy => <p className="mt-4 text-sm text-faint"> {s("Memeriksa…")} </p>
      | Broken(e) => <p className="mt-4 text-sm text-block"> {s(e)} </p>
      | Done(r) =>
        let rule = r.rule->Option.getOr("")
        let domain = r.domain->Option.getOr(r.input)
        let mine = custom->Array.find(c => c.domain == domain)
        let (tone, text) = switch r.verdict {
        | VBlocked => ("border-block/30 bg-block/[0.07]", `Cocok dengan aturan ${rule}. Dijawab ${Format.blockMode(blockMode)}, upstream tidak disentuh.`)
        | VExcepted => ("border-except/30 bg-except/[0.07]", `Aturan @@${rule} menang atas blokir. Query diteruskan.`)
        | VAllowed => ("border-pass/30 bg-pass/[0.07]", "Tidak ada aturan yang cocok. Query diteruskan ke upstream.")
        | VInvalid => ("border-warn/30 bg-warn/[0.07]", "Itu bukan nama domain. Gunakan huruf, angka, tanda hubung, dan titik.")
        }
        <div className={"mt-4 rounded-xl border p-4 " ++ tone}>
          {verdictBadge(r.verdict)}
          <div className="mt-2 truncate font-mono text-sm" title=domain> {s(domain)} </div>
          <p className="mt-1 text-[13px] text-pretty text-muted"> {s(text)} </p>
          {r.verdict == VInvalid
            ? React.null
            : <div className="mt-3 flex flex-wrap gap-2">
                {switch mine {
                | Some(_) =>
                  <button type_="button" className=btn onClick={_ => apply(domain, Api.dropRule(domain))}>
                    <Icon d=Icon.x className="size-3.5" />
                    {s("Hapus aturan kustom")}
                  </button>
                | None =>
                  r.verdict == VBlocked
                    ? <button type_="button" className=btn onClick={_ => apply(domain, Api.setRule(domain, ~allow=true))}>
                        <Icon d=Icon.check className="size-3.5 text-pass" />
                        {s("Izinkan domain ini")}
                      </button>
                    : <button type_="button" className=btn onClick={_ => apply(domain, Api.setRule(domain, ~allow=false))}>
                        <Icon d=Icon.ban className="size-3.5 text-block" />
                        {s("Blokir domain ini")}
                      </button>
                }}
              </div>}
        </div>
      }}
    </form>
  </Card>
}

// Uji aturan memakai parser dan matcher Rust lewat /api/test.
open Ui

let sampleRules = "# hosts\n0.0.0.0 ads.example.com tracker.example.net\n\n# adblock\n||doubleclick.test^\n||analytics.test^$important\n@@||ok.analytics.test^\n\n# plain\ntelemetry.example.org"
let sampleDomains = "ads.example.com\ncdn.ads.example.com\nexample.com\nwww.analytics.test\nok.analytics.test\napi.ok.analytics.test\nbukan domain"

module Field = {
  @react.component
  let make = (~label, ~hint, ~value, ~onChange, ~rows) =>
    <label className="block">
      <span className="mb-1.5 flex items-baseline justify-between text-xs font-medium">
        {s(label)}
        <span className="text-[11px] font-normal text-faint"> {s(hint)} </span>
      </span>
      <textarea
        className={input ++ " resize-y leading-relaxed"}
        rows
        value
        spellCheck=false
        onChange={e => onChange(ReactEvent.Form.target(e)["value"])}
      />
    </label>
}

@react.component
let make = () => {
  let (rules, setRules) = React.useState(() => sampleRules)
  let (domains, setDomains) = React.useState(() => sampleDomains)
  let key = Hooks.useDebounced(rules ++ "\u0000" ++ domains, ~delay=200)
  let result = Hooks.useRemote(() => Api.test(rules, domains->String.split("\n")), key)

  <Card title="Uji aturan" subtitle="Tempel aturan, ketik domain, lihat hasilnya. Daftar aktif tidak berubah." icon=Icon.flask>
    <div className="grid gap-5 px-5 pt-4 pb-5 lg:grid-cols-2">
      <div className="space-y-4">
        <Field label="Aturan" hint="hosts · adblock · plain" rows=11 value=rules onChange={v => setRules(_ => v)} />
        <Field label="Domain" hint="satu per baris" rows=7 value=domains onChange={v => setDomains(_ => v)} />
      </div>
      {switch result.data {
      | None => <Empty text="Menguji…" />
      | Some(t) =>
        let hits = t.results->Array.filter(r => r.verdict == VBlocked)->Array.length
        <div className="flex min-w-0 flex-col">
          <div className="grid grid-cols-3 gap-2">
            {[
              ("Blokir", Format.int(t.blockRules), "text-block"),
              ("Pengecualian", Format.int(t.allowRules), "text-except"),
              ("Kena", `${Int.toString(hits)}/${Int.toString(t.results->Array.length)}`, ""),
            ]
            ->Array.map(((label, value, tone)) =>
              <div key=label className="rounded-xl border border-line bg-ink/50 px-3 py-2.5">
                <div className="text-[11px] text-faint"> {s(label)} </div>
                <div className={`mt-0.5 text-lg font-semibold ${mono} ${tone}`}> {s(value)} </div>
              </div>
            )
            ->React.array}
          </div>
          <div className="mt-3 flex-1 overflow-hidden rounded-xl border border-line">
            <table className="w-full border-separate border-spacing-0 text-sm">
              <thead>
                <tr>
                  <th className=th> {s("Domain")} </th>
                  <th className=th> {s("Putusan")} </th>
                  <th className={th ++ " hidden sm:table-cell"}> {s("Aturan")} </th>
                </tr>
              </thead>
              <tbody>
                {t.results
                ->Array.mapWithIndex((r, i) =>
                  <tr key={Int.toString(i)} className="hover:bg-raised/60">
                    <td className={td ++ " w-full max-w-0 truncate font-mono text-[13px]"} title=r.input> {s(r.input)} </td>
                    <td className=td> {verdictBadge(r.verdict)} </td>
                    <td className={td ++ " hidden max-w-40 truncate font-mono text-xs text-muted sm:table-cell"}>
                      {s(
                        switch (r.verdict, r.rule) {
                        | (VExcepted, Some(x)) => "@@" ++ x
                        | (_, Some(x)) => x
                        | _ => "—"
                        },
                      )}
                    </td>
                  </tr>
                )
                ->React.array}
              </tbody>
            </table>
          </div>
          <p className="mt-3 text-xs text-faint">
            {s(`${Format.int(t.uniqueRules)} aturan unik. Diuji oleh parser dan matcher Rust yang sama dengan jalur DNS.`)}
          </p>
        </div>
      }}
    </div>
  </Card>
}

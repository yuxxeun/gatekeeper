open Ui

let filters = [("all", "Semua"), ("blocked", "Ditolak"), ("allowed", "Lolos"), ("failed", "Gagal")]

@react.component
let make = (~tick, ~now, ~onPick) => {
  let (filter, setFilter) = React.useState(() => "all")
  let (search, setSearch) = React.useState(() => "")
  let term = Hooks.useDebounced(search->String.trim->String.toLowerCase, ~delay=250)
  let outcome = filter == "all" ? None : Some(Api.outcome(filter))
  let log = Hooks.useRemote(
    () => Api.getQueries(~outcome, ~search=term),
    `${Int.toString(tick)}|${filter}|${term}`,
  )

  <Card
    title="Log query"
    subtitle="Langsung dari server. Klik domain untuk memeriksanya."
    icon=Icon.activity
    action={<Tabs options=filters value=filter onChange={k => setFilter(_ => k)} />}>
    <label className="relative mx-5 mt-4 block">
      <Icon d=Icon.search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-faint" />
      <input
        className={input ++ " pl-9"}
        placeholder="Saring domain…"
        value=search
        spellCheck=false
        onChange={e => setSearch(_ => ReactEvent.Form.target(e)["value"])}
      />
    </label>
    <div className="mt-3 max-h-[560px] overflow-auto px-2 pb-3">
      {switch log.data {
      | None => <Empty text="Memuat…" />
      | Some([]) => <Empty text={term == "" && filter == "all" ? "Belum ada query. Kirim satu, lalu lihat di sini." : "Tidak ada yang cocok."} />
      | Some(rows) =>
        <table className="w-full border-separate border-spacing-0 text-sm">
          <thead className="sticky top-0 z-10 bg-panel/95 backdrop-blur">
            <tr>
              <th className=th> {s("Waktu")} </th>
              <th className=th> {s("Domain")} </th>
              <th className={th ++ " hidden sm:table-cell"}> {s("Tipe")} </th>
              <th className={th ++ " hidden md:table-cell"}> {s("Klien")} </th>
              <th className=th> {s("Status")} </th>
              <th className={th ++ " hidden text-right sm:table-cell"}> {s("Latensi")} </th>
            </tr>
          </thead>
          <tbody>
            {rows
            ->Array.mapWithIndex((r, i) =>
              <tr key={Float.toString(r.ts) ++ Int.toString(i)} className="hover:bg-raised/70">
                <td className={td ++ " whitespace-nowrap text-xs text-faint " ++ mono} title={Format.ago(r.ts, ~now)}>
                  {s(Format.clock(r.ts))}
                </td>
                <td className={td ++ " w-full max-w-0"}>
                  <button
                    className="block max-w-full truncate text-left font-mono text-[13px] decoration-faint underline-offset-4 hover:underline"
                    title=r.domain
                    onClick={_ => onPick(r.domain)}>
                    {s(r.domain)}
                  </button>
                </td>
                <td className={td ++ " hidden text-xs text-muted sm:table-cell " ++ mono}> {s(r.qtype)} </td>
                <td className={td ++ " hidden whitespace-nowrap text-xs text-muted md:table-cell " ++ mono}> {s(r.client)} </td>
                <td className=td> {outcomeBadge(r.outcome)} </td>
                <td className={td ++ " hidden whitespace-nowrap text-right text-xs text-muted sm:table-cell " ++ mono}>
                  {r.cached ? <span className="mr-1.5 text-except" title="Dari cache"> {s("⚡")} </span> : React.null}
                  {s(Format.latency(r.micros))}
                </td>
              </tr>
            )
            ->React.array}
          </tbody>
        </table>
      }}
    </div>
  </Card>
}

open Ui

@react.component
let make = (~title, ~subtitle, ~icon, ~items: array<Api.ranked>, ~tone, ~onPick=?) => {
  let peak = items->Array.reduce(0., (m, r) => Math.max(m, r.count))
  <Card title subtitle icon>
    {items == []
      ? <Empty text="Belum ada data." />
      : <ol className="space-y-0.5 px-3 pt-3 pb-4">
          {items
          ->Array.mapWithIndex((r, i) => {
            let name =
              <span className="flex min-w-0 items-center gap-3">
                <span className={"w-5 shrink-0 text-right text-[11px] text-faint " ++ mono}> {s(Int.toString(i + 1))} </span>
                <span className="truncate font-mono text-[13px]"> {s(r.name)} </span>
              </span>
            <li key=r.name className="relative overflow-hidden rounded-lg">
              <div
                className={"absolute inset-y-1 left-0 rounded-md opacity-[0.14] transition-[width] duration-500 " ++ tone}
                style={{width: Float.toString(Format.ratio(r.count, peak) *. 100.) ++ "%"}}
              />
              <div className="relative flex items-center justify-between gap-3 px-2 py-1.5">
                {switch onPick {
                | Some(pick) =>
                  <button className="min-w-0 text-left decoration-faint underline-offset-4 hover:underline" title=r.name onClick={_ => pick(r.name)}>
                    name
                  </button>
                | None => name
                }}
                <span className={"shrink-0 text-xs text-muted " ++ mono}> {s(Format.num(r.count))} </span>
              </div>
            </li>
          })
          ->React.array}
        </ol>}
  </Card>
}

// Batang bertumpuk per menit. Jendela, puncak, dan sumbu dihitung server.
open Ui

@react.component
let make = (~data: Api.timeline) => {
  let (hover, setHover) = React.useState(() => None)
  let count = data.buckets->Array.length
  let pct = v => Float.toString(v /. Math.max(1., data.axisMax) *. 100.) ++ "%"
  let row = (color, label, value) =>
    <div className="mt-1 flex justify-between">
      <span className="inline-flex items-center gap-1.5 text-muted">
        <span className={"size-2 rounded-[2px] " ++ color} />
        {s(label)}
      </span>
      <span className=mono> {s(Format.num(value))} </span>
    </div>

  <div className="px-5 pt-4 pb-5">
    <div className="mb-4 flex items-baseline gap-2">
      <span className={"text-2xl font-semibold " ++ mono}> {s(Format.num(data.sum))} </span>
      <span className="text-sm text-muted"> {s(`query dalam ${Int.toString(count)} menit · puncak ${Format.num(data.peak)}/menit`)} </span>
    </div>
    <div className="relative">
      <div className="pointer-events-none absolute inset-0 flex flex-col justify-between">
        {[data.axisMax, data.axisMax /. 2., 0.]
        ->Array.map(v =>
          <div key={Float.toString(v)} className="flex items-center gap-2">
            <span className={"w-10 text-right text-[10px] text-faint " ++ mono}> {s(Format.compact(v))} </span>
            <span className="h-px flex-1 bg-line/70" />
          </div>
        )
        ->React.array}
      </div>
      <div
        className="relative ml-12 flex h-48 items-end gap-[2px]"
        onMouseLeave={_ => setHover(_ => None)}
        role="img"
        ariaLabel={`Query per menit, puncak ${Format.num(data.peak)}`}>
        {data.buckets
        ->Array.mapWithIndex((b, i) => {
          let passed = b.total -. b.blocked
          let dim = hover != None && hover != Some(i)
          <div
            key={Float.toString(b.minute)}
            className={"flex h-full flex-1 flex-col justify-end rounded-t-[4px] " ++ (hover == Some(i) ? "bg-fg/[0.04]" : "")}
            onMouseEnter={_ => setHover(_ => Some(i))}>
            {b.total > 0.
              ? <div
                  className={"flex min-h-[2px] flex-col gap-[2px] overflow-hidden rounded-t-[4px] transition-all duration-500 " ++ (dim ? "opacity-50" : "")}
                  style={{height: pct(b.total)}}>
                  {b.blocked > 0. ? <div className="min-h-[2px] bg-block" style={{flexGrow: Float.toString(b.blocked)}} /> : React.null}
                  {passed > 0. ? <div className="min-h-[2px] bg-pass" style={{flexGrow: Float.toString(passed)}} /> : React.null}
                </div>
              : <div className="h-[2px] rounded-full bg-line/80" />}
          </div>
        })
        ->React.array}
        {switch hover->Option.flatMap(i => data.buckets[i]->Option.map(b => (i, b))) {
        | Some((i, b)) =>
          let left = Math.min(88., Math.max(12., (Int.toFloat(i) +. 0.5) /. Int.toFloat(count) *. 100.))
          <div
            className="pointer-events-none absolute -top-2 z-10 w-44 -translate-x-1/2 -translate-y-full rounded-xl border border-line bg-raised/95 p-3 text-xs shadow-2xl backdrop-blur"
            style={{left: Float.toString(left) ++ "%"}}>
            <div className={"mb-1 text-muted " ++ mono}> {s(Format.hm(b.minute *. 60_000.))} </div>
            {row("bg-block", "Ditolak", b.blocked)}
            {row("bg-pass", "Lolos", b.total -. b.blocked)}
            <div className="mt-2 flex justify-between border-t border-line pt-2">
              <span className="text-muted"> {s("Total")} </span>
              <span className=mono> {s(Format.num(b.total))} </span>
            </div>
          </div>
        | None => React.null
        }}
      </div>
      <div className={"ml-12 mt-2 flex justify-between text-[10px] text-faint " ++ mono}>
        <span> {s("−60 mnt")} </span>
        <span> {s("−30 mnt")} </span>
        <span> {s("sekarang")} </span>
      </div>
    </div>
  </div>
}

module Legend = {
  @react.component
  let make = () =>
    <div className="flex items-center gap-4 text-xs text-muted">
      {[("bg-pass", "Lolos"), ("bg-block", "Ditolak")]
      ->Array.map(((c, l)) =>
        <span key=l className="inline-flex items-center gap-1.5">
          <span className={"size-2.5 rounded-[3px] " ++ c} />
          {s(l)}
        </span>
      )
      ->React.array}
    </div>
}

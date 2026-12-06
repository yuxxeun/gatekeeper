// Komponen dasar dashboard.

let s = React.string
let mono = "font-mono tabular-nums"
let btn = "inline-flex items-center gap-2 rounded-lg border border-line bg-raised px-3 py-1.5 text-xs font-semibold text-fg transition hover:border-faint hover:bg-line/60 disabled:cursor-not-allowed disabled:opacity-50"
let input = "w-full rounded-lg border border-line bg-ink/70 px-3 py-2 font-mono text-sm text-fg placeholder:text-faint outline-none transition focus:border-block/60 focus:ring-2 focus:ring-block/20"

module Icon = {
  let shield = "M12 3 4 6v6c0 4.5 3.4 8.3 8 9 4.6-.7 8-4.5 8-9V6l-8-3ZM9 12l2 2 4-4"
  let ban = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18ZM5.6 5.6l12.8 12.8"
  let check = "M20 6 9 17l-5-5"
  let search = "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14ZM20 20l-3.5-3.5"
  let refresh = "M21 12a9 9 0 1 1-2.6-6.4L21 8M21 3v5h-5"
  let pause = "M9 5v14M15 5v14"
  let play = "M7 4v16l13-8Z"
  let activity = "M3 12h4l3 8 4-16 3 8h4"
  let file = "M14 3H6v18h12V7l-4-4ZM14 3v4h4M9 13h6M9 17h4"
  let flask = "M9 3h6M10 3v6L4.2 19a1.4 1.4 0 0 0 1.2 2h13.2a1.4 1.4 0 0 0 1.2-2L14 9V3M7 15h10"
  let alert = "M12 3 2 20h20L12 3ZM12 10v4M12 17h.01"
  let users = "M9 4.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7ZM2.5 20a6.5 6.5 0 0 1 13 0M16 4.5a3.5 3.5 0 0 1 0 7M21.5 20a6.5 6.5 0 0 0-4-6"
  let arrow = "M5 12h14M13 6l6 6-6 6"
  let bolt = "M13 2 4 14h7l-1 8 9-12h-7l1-8Z"
  let server = "M5 4h14a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM5 13h14a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2ZM7 7.5h.01M7 16.5h.01"
  let x = "M6 6l12 12M18 6 6 18"

  @react.component
  let make = (~d, ~className="size-4") =>
    <svg
      className
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      ariaHidden=true>
      <path d />
    </svg>
}

module Card = {
  @react.component
  let make = (~title, ~subtitle, ~icon, ~action=React.null, ~className="", ~children) =>
    <section className={"rounded-2xl border border-line bg-panel/85 backdrop-blur " ++ className}>
      <header className="flex flex-wrap items-start justify-between gap-3 px-5 pt-5">
        <div className="flex items-start gap-3">
          <span className="mt-0.5 grid size-7 shrink-0 place-items-center rounded-lg border border-line bg-raised text-muted">
            <Icon d=icon className="size-3.5" />
          </span>
          <div>
            <h2 className="text-[15px] font-semibold tracking-tight"> {s(title)} </h2>
            <p className="mt-0.5 text-[13px] text-muted"> {s(subtitle)} </p>
          </div>
        </div>
        action
      </header>
      children
    </section>
}

/// Lencana status: warna selalu ditemani label, bukan warna saja.
module Badge = {
  @react.component
  let make = (~tone, ~label) => {
    let c = switch tone {
    | "block" => "text-block bg-block/10 ring-block/25"
    | "pass" => "text-pass bg-pass/10 ring-pass/25"
    | "except" => "text-except bg-except/10 ring-except/25"
    | _ => "text-warn bg-warn/10 ring-warn/25"
    }
    <span
      className={"inline-flex items-center gap-1.5 whitespace-nowrap rounded-md px-2 py-0.5 text-[11px] font-semibold uppercase tracking-wider ring-1 ring-inset " ++ c}>
      <span className="size-1.5 rounded-full bg-current" />
      {s(label)}
    </span>
  }
}

let outcomeBadge = (o: Api.outcome) =>
  switch o {
  | Blocked => <Badge tone="block" label="Ditolak" />
  | Allowed => <Badge tone="pass" label="Lolos" />
  | Excepted => <Badge tone="except" label="Dikecualikan" />
  | Failed => <Badge tone="warn" label="Gagal" />
  }

let verdictBadge = (v: Api.verdict) =>
  switch v {
  | VBlocked => <Badge tone="block" label="Ditolak" />
  | VAllowed => <Badge tone="pass" label="Lolos" />
  | VExcepted => <Badge tone="except" label="Dikecualikan" />
  | VInvalid => <Badge tone="warn" label="Tidak valid" />
  }

module Empty = {
  @react.component
  let make = (~text) =>
    <div className="m-3 grid place-items-center rounded-xl border border-dashed border-line px-4 py-10 text-center text-sm text-faint">
      {s(text)}
    </div>
}

module Tabs = {
  @react.component
  let make = (~options: array<(string, string)>, ~value, ~onChange) =>
    <div className="inline-flex rounded-lg border border-line bg-ink/60 p-0.5" role="tablist">
      {options
      ->Array.map(((key, label)) =>
        <button
          key
          role="tab"
          ariaSelected={key == value}
          onClick={_ => onChange(key)}
          className={"rounded-md px-2.5 py-1 text-xs font-medium transition " ++ (
            key == value ? "bg-raised text-fg ring-1 ring-line" : "text-muted hover:text-fg"
          )}>
          {s(label)}
        </button>
      )
      ->React.array}
    </div>
}

let th = "px-3 py-2 text-left text-[11px] font-medium uppercase tracking-[0.12em] text-faint"
let td = "border-t border-line/60 px-3 py-2"

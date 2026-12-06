type remote<'a> = {data: option<'a>, error: option<string>}

/// Ambil data setiap `key` berubah; data lama tetap tampil kalau gagal.
let useRemote = (fetcher: unit => promise<result<'a, string>>, key: string): remote<'a> => {
  let (state, set) = React.useState((): remote<'a> => {data: None, error: None})
  React.useEffect1(() => {
    let alive = ref(true)
    fetcher()
    ->Promise.thenResolve(r =>
      if alive.contents {
        set(prev =>
          switch r {
          | Ok(v) => {data: Some(v), error: None}
          | Error(e) => {...prev, error: Some(e)}
          }
        )
      }
    )
    ->ignore
    Some(() => alive := false)
  }, [key])
  state
}

let useTick = (~every, ~paused) => {
  let (tick, set) = React.useState(() => 0)
  React.useEffect1(() =>
    paused
      ? None
      : {
          let id = setInterval(() => set(t => t + 1), every)
          Some(() => clearInterval(id))
        }
  , [paused])
  tick
}

let useDebounced = (value: string, ~delay) => {
  let (settled, set) = React.useState(() => value)
  React.useEffect1(() => {
    let id = setTimeout(() => set(_ => value), delay)
    Some(() => clearTimeout(id))
  }, [value])
  settled
}

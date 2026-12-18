Declares a business-day calendar (since 0.3): which days are not business
days, and in which time zone a day starts.

```rust,ignore
define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt",
                   tz: "America/Sao_Paulo" }
```

- **`weekend`** (required): the days of the week that are never business
  days (`mon` ... `sun`, each once; `[]` for none). At least one day
  stays a business day.
- **`holidays`** (required): a file, read with `include_str!` relative to
  the file that declares the calendar, of one `YYYY-MM-DD` per line, in
  increasing order, each date once (at most
  [`MAX_HOLIDAYS`](../aprumo/schedule/constant.MAX_HOLIDAYS.html)). The
  file may be empty. It is the whole truth: a holiday it does not list is
  a business day. `base explain <calendar>` shows its last holiday.
- **`tz`** (required): the IANA zone of the calendar (`"UTC"` is written
  out too). The form is checked when the app compiles; the name is checked
  against the database's zones when a worker starts.

A handler reads it in `after: N business_days(<calendar>)` (its row is due
N business days later, at the same local time) and in
`on: Tick("<cron>", tz: <calendar>)` (the cron reads local time of that
zone). Listed in [`catalog!`](macro.catalog.html) under `calendars`.

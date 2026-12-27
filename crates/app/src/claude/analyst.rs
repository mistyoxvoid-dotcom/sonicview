//! The agent's data tools for analysts: bars for any symbol and interval
//! (not only the chart's), a symbol's facts, writing results to a CSV file
//! in the scripts folder (bars, an indicator's values, a strategy's trades,
//! the screener's rows) without passing them through the model, and the
//! Pine debugger's values.

use super::control::{Wait, Waiting, iso, parse_time, st};
use super::tools::{Then, error, pretty, text};
use crate::app::App;
use serde_json::{Value, json};
use sonicview_core::{Bar, Symbol, Timeframe};
use std::path::PathBuf;
use std::time::Instant;

/// Hub fetch numbers for the agent's bars (clear of every other user's).
pub const FETCH_BASE: u64 = 1 << 47;

/// The most bars one call fetches or writes.
const MOST_BARS: usize = 20_000;
/// The most rows a call answers with as text (a file takes them all).
const MOST_SHOWN: usize = 1_000;

/// A call that waits for a symbol search: what it does with the symbol.
#[derive(Clone, Debug)]
pub struct DataCall {
    pub req: u64,
    pub kind: &'static str,
    pub args: Value,
}

/// A file in the scripts folder the agent may write: relative, no `..`,
/// ending in `.csv`.
fn csv_path(dir: &std::path::Path, file: &str) -> Result<PathBuf, String> {
    let f = file.trim().replace('\\', "/");
    if f.is_empty() {
        return Err("Give a file name, e.g. exports/btc-daily.csv (in the scripts folder).".into());
    }
    let p = std::path::Path::new(&f);
    if p.is_absolute() || f.starts_with('/') || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err(
            "The file must be inside the scripts folder: a name like exports/btc.csv, no .. or full path.".into(),
        );
    }
    let f = if f.to_ascii_lowercase().ends_with(".csv") {
        f
    } else {
        format!("{f}.csv")
    };
    Ok(dir.join(f))
}

/// Writes `csv` to `file` in the scripts folder.
fn write_csv(dir: &std::path::Path, file: &str, csv: &str) -> Result<String, String> {
    let path = csv_path(dir, file)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't make the folder: {e}"))?;
    }
    std::fs::write(&path, csv).map_err(|e| format!("Couldn't write the file: {e}"))?;
    Ok(path
        .strip_prefix(dir)
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\\', "/"))
}

pub(super) fn bars_csv(bars: &[Bar]) -> String {
    let mut csv = String::from("time,open,high,low,close,volume\n");
    for b in bars {
        csv.push_str(&format!(
            "{},{},{},{},{},{}\n",
            iso(b.time),
            b.open,
            b.high,
            b.low,
            b.close,
            b.volume
        ));
    }
    csv
}

/// A whole-number count argument in `1..=most`: `(n, capped)`; `default`
/// when absent. Errors instead of silently clamping zero or negatives.
fn count_of(a: &Value, default: usize, most: usize) -> Result<(usize, bool), String> {
    match a.get("count") {
        None | Some(Value::Null) => Ok((default.min(most), false)),
        Some(_) => {
            let v = super::control::num_arg(a, "count")?
                .ok_or_else(|| "count must be a whole number of at least 1.".to_string())?;
            if v.fract() != 0.0 || v < 1.0 {
                return Err("count must be a whole number of at least 1.".into());
            }
            let n = v as usize;
            Ok((n.min(most), n > most))
        }
    }
}

/// The bars of `bars` in the call's range: from `from` to `to`, at most
/// `count` (from the start of a range, else the latest). `(lo, hi, truncated)`.
pub(super) fn in_range(bars: &[Bar], a: &Value, most: usize) -> Result<(usize, usize, bool), String> {
    let at = |k: &str, end: bool| -> Result<Option<i64>, String> {
        match a.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => {
                let t = if end {
                    super::control::parse_end(v)
                } else {
                    parse_time(v)
                };
                t.map(Some)
                    .ok_or_else(|| format!("{k} isn't a date or time: use e.g. 2026-01-15 or 2026-01-15T10:00:00Z."))
            }
        }
    };
    let from = at("from", false)?;
    let to = at("to", true)?;
    if let (Some(f), Some(t)) = (from, to)
        && f > t
    {
        return Err("from must not be after to.".into());
    }
    let ranged = from.is_some() || to.is_some();
    let (n, capped) = count_of(a, if ranged { most } else { 100 }, most)?;
    let hi = to.map_or(bars.len(), |t| bars.partition_point(|b| b.time <= t));
    let lo = match from {
        Some(f) => bars.partition_point(|b| b.time < f).min(hi),
        None => hi.saturating_sub(n),
    };
    let end = hi.min(lo + n);
    Ok((lo, end, capped || end < hi))
}

/// CSV for a range request, plus whether it was cut at the limit.
pub(super) fn range_csv(
    bars: &[Bar],
    a: &Value,
    most: usize,
    symbol_note: Option<&str>,
) -> Result<(String, usize, bool), String> {
    let (lo, hi, truncated) = in_range(bars, a, most)?;
    let mut csv = bars_csv(&bars[lo..hi]);
    if truncated {
        let source = symbol_note.map_or(String::new(), |s| format!(" of {s}"));
        csv.push_str(&format!(
            "# truncated: showing {} bars{}; narrow the range or pass count (at most {} here)\n",
            hi - lo,
            source,
            most
        ));
    }
    Ok((csv, hi - lo, truncated))
}

/// A table of JSON rows as CSV, columns in the order first seen.
fn rows_csv(rows: &[Value]) -> String {
    let mut cols: Vec<String> = Vec::new();
    for r in rows {
        for k in r.as_object().into_iter().flat_map(|o| o.keys()) {
            if !cols.contains(k) {
                cols.push(k.clone());
            }
        }
    }
    // The symbol first (JSON objects come with their keys sorted).
    if let Some(i) = cols.iter().position(|c| c == "symbol") {
        let c = cols.remove(i);
        cols.insert(0, c);
    }
    let cell = |v: Option<&Value>| match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => sonicview_engine::quant::export::cell(s),
        Some(v) => v.to_string(),
    };
    let mut out = cols.join(",");
    out.push('\n');
    for r in rows {
        let line: Vec<String> = cols.iter().map(|c| cell(r.get(c))).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    out
}

impl App {
    /// `get_bars` (or `export` of bars) for a symbol or interval other than
    /// the active chart's. `None`: it's the chart's own.
    pub(super) fn bars_elsewhere(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Option<Value>> {
        let sym = st(a, "symbol");
        let tf = match st(a, "timeframe") {
            "" => self.chart.tf,
            t => match Timeframe::parse(t) {
                Some(tf) => tf,
                None => return Some(Some(error(format!("No interval \"{t}\": e.g. 5, 60, 1D, 1W.")))),
            },
        };
        let here = sym.is_empty()
            || sym.eq_ignore_ascii_case(&self.chart.symbol.id)
            || sym.eq_ignore_ascii_case(self.chart.symbol.ticker());
        if here && tf == self.chart.tf {
            return None;
        }
        let mut args = a.clone();
        args["timeframe"] = json!(tf.label());
        if here {
            let s = self.chart.symbol.clone();
            return Some(self.fetch_bars(ctx, s, tf, args));
        }
        Some(self.search_for_data(ctx, sym, "bars", args))
    }

    /// Looks `query` up, then does `kind` with the best match.
    fn search_for_data(
        &mut self,
        ctx: (u64, &str, &Value),
        query: &str,
        kind: &'static str,
        args: Value,
    ) -> Option<Value> {
        self.claude.data_seq += 1;
        let req = self.claude.data_seq;
        self.claude.data_calls.push(DataCall { req, kind, args });
        let r = self.search_then(ctx, query, Then::Data { req });
        if r.is_some() {
            self.claude.data_calls.retain(|c| c.req != req);
        }
        r
    }

    /// A symbol search for a data call came back.
    pub(super) fn data_found(&mut self, ctx: (u64, &str, &Value), req: u64, sym: Option<Symbol>, query: &str) {
        let Some(i) = self.claude.data_calls.iter().position(|c| c.req == req) else {
            return;
        };
        let call = self.claude.data_calls.remove(i);
        let Some(sym) = sym else {
            self.tool_answer(ctx.0, ctx.1, ctx.2, error(format!("Nothing matches \"{query}\".")));
            return;
        };
        let answer = match call.kind {
            "info" => Some(self.symbol_facts(&sym)),
            _ => {
                let tf = Timeframe::parse(st(&call.args, "timeframe")).unwrap_or(self.chart.tf);
                self.fetch_bars(ctx, sym, tf, call.args)
            }
        };
        if let Some(r) = answer {
            self.tool_answer(ctx.0, ctx.1, ctx.2, r);
        }
    }

    /// Asks the hub for `sym`'s bars on `tf`; the call is answered when they
    /// come.
    fn fetch_bars(
        &mut self,
        (chat, request, id): (u64, &str, &Value),
        sym: Symbol,
        tf: Timeframe,
        args: Value,
    ) -> Option<Value> {
        // Validate the range before asking for bars.
        if let Err(e) = in_range(&[], &args, MOST_BARS) {
            return Some(error(e));
        }
        let from = args.get("from").and_then(parse_time);
        let to = args.get("to").and_then(super::control::parse_end);
        let file = st(&args, "file");
        let most = if file.is_empty() { MOST_SHOWN } else { MOST_BARS };
        let ranged = from.is_some() || to.is_some();
        let want = match count_of(&args, if ranged { most } else { 100 }, most) {
            Ok((n, _)) => n,
            Err(e) => return Some(error(e)),
        };
        // Enough to reach back to `from` (or to the start of the `to` range).
        let step = tf.millis().unwrap_or(86_400_000);
        let start = from.or_else(|| to.map(|t| t - (want as i64) * step));
        let back = start
            .map(|f| ((jiff::Timestamp::now().as_millisecond() - f) / step.max(1)).max(0) as usize + 2)
            .unwrap_or(0);
        let count = want.max(back).min(MOST_BARS);
        self.claude.fetch_seq += 1;
        let seq = FETCH_BASE + self.claude.fetch_seq;
        self.hub.send(sonicview_data::Request::Fetch {
            seq,
            symbol: sym.clone(),
            tf,
            count,
        });
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Fetch {
                seq,
                symbol: sym.id,
                args,
            },
            since: Instant::now(),
        });
        None
    }

    /// The hub's answer to one of the agent's fetches.
    pub(crate) fn claude_fetched(&mut self, seq: u64, result: Result<Vec<Bar>, String>) {
        self.claude.fetched.insert(seq, result);
    }

    /// The answer to a fetch that came in: the bars as CSV, or written to
    /// the call's file.
    pub(super) fn fetched_answer(&mut self, symbol: &str, args: &Value, result: Result<Vec<Bar>, String>) -> Value {
        let bars = match result {
            Ok(b) if !b.is_empty() => b,
            Ok(_) => return error(format!("{symbol} has no bars on that interval.")),
            Err(e) => return error(format!("Couldn't get {symbol}'s bars: {e}")),
        };
        let file = st(args, "file");
        let most = if file.is_empty() { MOST_SHOWN } else { MOST_BARS };
        let mut a = args.clone();
        if !file.is_empty() && a.get("count").is_none() && a.get("from").is_none() {
            a["count"] = json!(MOST_BARS);
        }
        let tf = st(args, "timeframe");
        let (csv, rows, truncated) = match range_csv(&bars, &a, most, Some(&format!("{symbol} {tf}"))) {
            Ok(x) => x,
            Err(e) => return error(e),
        };
        if file.is_empty() {
            return text(csv);
        }
        let _ = truncated;
        match write_csv(&self.scripts_dir(), file, &csv) {
            Ok(f) => text(format!(
                "Wrote {} bars of {symbol} {} to {f} in the scripts folder.",
                rows, tf
            )),
            Err(e) => error(e),
        }
    }

    /// `symbol_info`: what a symbol is, where it trades and when.
    pub(crate) fn tool_symbol_info(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        let q = st(a, "symbol");
        if q.is_empty()
            || q.eq_ignore_ascii_case(&self.chart.symbol.id)
            || q.eq_ignore_ascii_case(self.chart.symbol.ticker())
        {
            let s = self.chart.symbol.clone();
            return Some(self.symbol_facts(&s));
        }
        self.search_for_data(ctx, q, "info", a.clone())
    }

    pub(super) fn symbol_facts(&self, s: &Symbol) -> Value {
        use sonicview_core::calendar::{self, Market, State};
        let market = Market::of(s);
        let now = jiff::Timestamp::now().as_millisecond();
        let session = if market == Market::Forex {
            // FX trades Sunday 17:00 to Friday 17:00 New York, around the
            // clock; while closed the session is the next one.
            let (open, opens) = match calendar::state(market, now) {
                State::Open => (
                    true,
                    sonicview_core::bartime::forex_day_open(sonicview_core::bartime::forex_day(now)),
                ),
                State::Closed(Some(at)) => (false, at),
                State::Closed(None) => (false, now),
            };
            let closes = if open {
                sonicview_core::bartime::forex_day_open(sonicview_core::bartime::forex_day(now) + 1)
            } else {
                // The open is Sunday 17:00 NY; that week ends Friday 17:00 NY.
                let d = sonicview_core::bartime::forex_day(opens + 3_600_000);
                sonicview_core::bartime::forex_day_open(d + 5)
            };
            Some(json!({
                "open_now": open,
                "session_opens": iso(opens),
                "session_closes": iso(closes),
                "next_change": iso(if open { closes } else { opens }),
            }))
        } else {
            crate::sessions::market_window(market, now).map(|(open, (o, c), next)| {
                json!({
                    "open_now": open,
                    "session_opens": iso(o),
                    "session_closes": iso(c),
                    "next_change": iso(next),
                })
            })
        };
        let _ = calendar::state;
        let on_chart = self.chart.symbol.id == s.id;
        // Some sources (OANDA's bare symbols) give only the exchange as the
        // description; name the instrument the way the FX pair is named.
        let mut description = s.description.clone();
        if description.trim().is_empty() || description.eq_ignore_ascii_case(s.exchange()) || description == "OANDA" {
            let t = s.ticker();
            if s.kind == sonicview_core::AssetKind::Forex && t.len() >= 6 {
                description = sonicview_core::starter_watchlist()
                    .into_iter()
                    .find(|x| x.kind == sonicview_core::AssetKind::Forex && x.ticker().eq_ignore_ascii_case(t))
                    .map(|x| x.description)
                    .unwrap_or_else(|| format!("{} / {}", &t[..3], &t[3..6]));
            }
        }
        let mut o = json!({
            "symbol": s.id,
            "description": description,
            "exchange": s.exchange(),
            "kind": format!("{:?}", s.kind).to_lowercase(),
            "currency": s.currency,
            "tick_size": s.tick_size,
            "min_quantity": (s.min_qty > 0.0).then_some(s.min_qty),
            "timezone": s.timezone,
            "trades_around_the_clock": matches!(market, Market::Crypto | Market::Forex),
            "session": session,
            "delayed_minutes": sonicview_data::hub::delayed_minutes(s),
        });
        if on_chart && let Some(b) = self.chart.bars.last() {
            o["last_price"] = json!(b.close);
            o["chart_timeframe"] = json!(self.chart.tf.label());
        }
        o["earnings_and_dividends"] = json!(if on_chart {
            "calendar (with no markets) lists this symbol's dividends, splits and earnings"
        } else {
            "open_symbol it first, then calendar lists its dividends, splits and earnings"
        });
        pretty(&o)
    }

    /// `export`: writes data straight to a CSV file in the scripts folder,
    /// without it passing through the chat.
    pub(crate) fn tool_export(&mut self, ctx: (u64, &str, &Value), a: &Value) -> Option<Value> {
        let file = st(a, "file");
        if let Err(e) = csv_path(&self.scripts_dir(), file) {
            return Some(error(e));
        }
        let dir = self.scripts_dir();
        let done = |r: Result<String, String>, what: String| match r {
            Ok(f) => text(format!("Wrote {what} to {f} in the scripts folder.")),
            Err(e) => error(e),
        };
        match st(a, "what") {
            "bars" | "" => {
                if let Some(r) = self.bars_elsewhere(ctx, a) {
                    return r;
                }
                let mut args = a.clone();
                args["timeframe"] = json!(self.chart.tf.label());
                let bars = self.chart.bars.clone();
                let id = self.chart.symbol.id.clone();
                Some(self.fetched_answer(&id, &args, Ok(bars)))
            }
            "indicator" => {
                let Some(uid) = self.find_study(st(a, "name")) else {
                    return Some(error(format!(
                        "Nothing called \"{}\" is on the chart. get_chart lists what is.",
                        st(a, "name")
                    )));
                };
                let mut args = a.clone();
                if args.get("count").is_none() && args.get("from").is_none() {
                    args["count"] = json!(MOST_BARS);
                }
                let (csv, n) = match self.indicator_csv(uid, &args, MOST_BARS) {
                    Ok(x) => x,
                    Err(e) => return Some(error(e)),
                };
                Some(done(
                    write_csv(&dir, file, &csv),
                    format!("{n} bars of {}", st(a, "name")),
                ))
            }
            "trades" => match self.strategy_for(a) {
                Some(run) => {
                    let csv = crate::strategy::trades_csv(&run.broker, &self.chart.tz);
                    let n = csv.lines().count().saturating_sub(1);
                    Some(done(write_csv(&dir, file, &csv), format!("{n} rows of trades")))
                }
                None => Some(error(
                    "No strategy on the chart. Add a strategy script first (indicator add {file: \"…\"}).",
                )),
            },
            "screener" => {
                let r = self.screener_results(usize::MAX);
                let parsed: Value = r["content"][0]["text"]
                    .as_str()
                    .and_then(|t| serde_json::from_str(t).ok())
                    .unwrap_or_default();
                let rows = parsed["rows"].as_array().cloned().unwrap_or_default();
                if rows.is_empty() {
                    return Some(error(
                        "The screener has no rows: run it first (screener with action run).",
                    ));
                }
                Some(done(
                    write_csv(&dir, file, &rows_csv(&rows)),
                    format!("{} screener rows", rows.len()),
                ))
            }
            other => Some(error(format!(
                "Can't export \"{other}\": bars, indicator, trades or screener."
            ))),
        }
    }

    /// An indicator's values on the chart's bars as CSV (time, then each
    /// plot), and how many rows.
    pub(super) fn indicator_csv(&self, uid: u64, a: &Value, most: usize) -> Result<(String, usize), String> {
        let sv = self
            .chart
            .studies
            .iter()
            .find(|s| s.uid == uid)
            .ok_or("That study just went away.")?;
        if self.study_loading_note(sv).is_some() {
            return Err(format!(
                "{} is still loading: its daily history is on its way. Try again in a moment.",
                sv.title(true)
            ));
        }
        let meta = sv.meta();
        // Every plot with values (a candle's high, low and close parts too),
        // not bgcolor/barcolor.
        let plots: Vec<usize> = (0..meta.plots.len())
            .filter(|&i| !sv.inst.plot_spec(i).style.colors_only())
            .collect();
        let bars = &self.chart.bars;
        if bars.is_empty() {
            return Err("The chart has no bars yet.".into());
        }
        let (lo, hi, _) = in_range(bars, a, most)?;
        let mut csv = String::from("time");
        for &i in &plots {
            csv.push(',');
            csv.push_str(&sonicview_engine::quant::export::cell(sv.inst.plot_spec(i).title));
        }
        csv.push('\n');
        for k in lo..hi {
            csv.push_str(&iso(bars[k].time));
            for &i in &plots {
                csv.push(',');
                // A plot shifted forward (Ichimoku's spans) is read where it shows.
                let v = sv
                    .plot_source(i, k, bars.len())
                    .and_then(|src| sv.inst.out.plots.get(i)?.get(src).copied())
                    .filter(|v| v.is_finite());
                if let Some(v) = v {
                    csv.push_str(&v.to_string());
                }
            }
            csv.push('\n');
        }
        Ok((csv, hi - lo))
    }

    /// `debug_script`: runs a Pine script in the debugger over the chart's
    /// bars and answers with its variables, bar by bar.
    pub(crate) fn tool_debug(&mut self, (chat, request, id): (u64, &str, &Value), a: &Value) -> Option<Value> {
        let file = self.script_arg(a);
        let (src, key) = if !file.is_empty() {
            let Some(key) = self.script_at(&file) else {
                return Some(error(format!("No script {file} in the scripts folder.")));
            };
            if crate::scripting::Lang::of(&key) != Some(crate::scripting::Lang::Pine) {
                return Some(error("The debugger runs Pine scripts only."));
            }
            let Ok(src) = std::fs::read_to_string(self.scripts_dir().join(&key)) else {
                return Some(error(format!("Couldn't read {key} from the scripts folder.")));
            };
            (src, key)
        } else {
            let Some(doc) = self.editor.doc() else {
                return Some(error("No script is open in the Editor: give file."));
            };
            if doc.lang != crate::scripting::Lang::Pine {
                return Some(error("The debugger runs Pine scripts only."));
            }
            (doc.text.clone(), doc.key.clone())
        };
        // Never change the Editor's open file just to debug another script.
        self.debug_source(src, key.clone());
        self.claude.waiting.push(Waiting {
            chat,
            request: request.to_string(),
            id: id.clone(),
            wait: Wait::Debug {
                file: key,
                args: a.clone(),
            },
            since: Instant::now(),
        });
        None
    }

    /// The debugger's answer, once its run is done.
    pub(super) fn debug_answer(&mut self, file: &str, a: &Value) -> Option<Value> {
        let dbg = &self.editor.debug;
        if dbg.running() {
            return None;
        }
        let Some(t) = dbg.trace.as_ref().filter(|t| t.key == file) else {
            let why = if dbg.status.is_empty() {
                "The debugger didn't run.".to_string()
            } else {
                dbg.status.clone()
            };
            return Some(error(why));
        };
        let wanted = super::control::list(a, "vars");
        let cols: Vec<usize> = (0..t.vars.len())
            .filter(|&i| wanted.is_empty() || wanted.iter().any(|w| w.eq_ignore_ascii_case(&t.vars[i].0)))
            .collect();
        let bars: Vec<Bar> = t
            .times
            .iter()
            .map(|&time| Bar {
                time,
                open: 0.0,
                high: 0.0,
                low: 0.0,
                close: 0.0,
                volume: 0.0,
                quote_volume: None,
            })
            .collect();
        let file_out = st(a, "file_out");
        let most = if file_out.is_empty() { 200 } else { MOST_BARS };
        let mut args = a.clone();
        if args.get("count").is_none() && args.get("from").is_none() {
            args["count"] = json!(if file_out.is_empty() { 20 } else { MOST_BARS });
        }
        let (lo, hi, _) = match in_range(&bars, &args, most) {
            Ok(x) => x,
            Err(e) => return Some(error(e)),
        };
        let mut csv = String::from("time");
        for &c in &cols {
            csv.push(',');
            csv.push_str(&sonicview_engine::quant::export::cell(&t.vars[c].0));
        }
        csv.push('\n');
        for k in lo..hi {
            csv.push_str(&iso(t.times[k]));
            for &c in &cols {
                csv.push(',');
                csv.push_str(&sonicview_engine::quant::export::cell(
                    t.values[k].get(c).map_or("", String::as_str),
                ));
            }
            csv.push('\n');
        }
        let error_note = t.error.as_ref().map(|(k, e)| {
            format!(
                "Stopped with an error at {}: {e}\n",
                t.times.get(*k).map_or(String::new(), |&x| iso(x))
            )
        });
        if !file_out.is_empty() {
            return Some(match write_csv(&self.scripts_dir(), file_out, &csv) {
                Ok(f) => text(format!(
                    "{}Wrote {} bars of {} variables to {f} in the scripts folder.",
                    error_note.unwrap_or_default(),
                    hi - lo,
                    cols.len()
                )),
                Err(e) => error(e),
            });
        }
        let vars: Vec<String> = t.vars.iter().map(|(n, line)| format!("{n} (line {line})")).collect();
        Some(text(format!(
            "{}Variables: {}.\n{csv}",
            error_note.unwrap_or_default(),
            vars.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_stay_in_the_scripts_folder() {
        let dir = std::path::Path::new("/s");
        assert_eq!(csv_path(dir, "exports/btc").unwrap(), dir.join("exports/btc.csv"));
        assert_eq!(csv_path(dir, "a.CSV").unwrap(), dir.join("a.CSV"));
        for bad in ["", "../x.csv", "/etc/x.csv", "a/../../x.csv", "./x.csv"] {
            assert!(csv_path(dir, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rows_become_a_table() {
        let rows = vec![
            json!({"symbol": "A", "rsi": 50.5}),
            json!({"symbol": "B,C", "change": -1}),
        ];
        assert_eq!(rows_csv(&rows), "symbol,rsi,change\nA,50.5,\n\"B,C\",,-1\n");
    }
    #[test]
    fn range_filters_validate_and_end_dates_include_the_day() {
        let start = jiff::civil::date(2026, 1, 1)
            .to_zoned(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_millisecond();
        let mk = |n: usize| -> Vec<Bar> {
            (0..n)
                .map(|h| Bar {
                    time: start + h as i64 * 3_600_000,
                    open: 100.0,
                    high: 101.0,
                    low: 99.0,
                    close: 100.0 + h as f64,
                    volume: 1.0,
                    quote_volume: None,
                })
                .collect()
        };
        let bars = mk(48);
        // Date-only `to` includes the whole day, so from == to is one full day.
        let (lo, hi, _) = in_range(&bars, &json!({"from": "2026-01-01", "to": "2026-01-01"}), 1000).unwrap();
        assert_eq!((lo, hi), (0, 24));
        // An explicit time is inclusive too.
        let (_, hi, _) = in_range(&bars, &json!({"to": "2026-01-01T05:00:00Z"}), 1000).unwrap();
        assert_eq!(hi, 6);
        // With from/to but no count, the range's cap applies instead of 100.
        let many = mk(150);
        let (lo, hi, trunc) = in_range(&many, &json!({"from": "2026-01-01"}), 1000).unwrap();
        assert_eq!((lo, hi - lo, trunc), (0, 150, false));
        // count must be a whole number >= 1; bad dates and backwards ranges error.
        for c in [json!(0), json!(-1), json!(1.5), json!("nope")] {
            assert!(in_range(&bars, &json!({"count": c}), 1000).is_err(), "{c}");
        }
        let e = in_range(&bars, &json!({"from": "not-a-date"}), 1000).unwrap_err();
        assert!(e.contains("from isn't a date or time"), "{e}");
        let e = in_range(&bars, &json!({"from": "2026-01-02", "to": "2026-01-01"}), 1000).unwrap_err();
        assert!(e.contains("from must not be after to"), "{e}");
        // Caps say so instead of clamping silently.
        let (lo, hi, trunc) = in_range(&bars, &json!({"count": 1000}), 10).unwrap();
        assert_eq!(hi - lo, 10);
        assert!(trunc);
        let (csv, n, trunc) = range_csv(&bars, &json!({"count": 2}), 1000, Some("X 1H")).unwrap();
        assert_eq!(n, 2);
        assert!(!trunc);
        assert!(csv.starts_with("time,open,high,low,close,volume\n"), "{csv}");
        assert!(!csv.lines().any(|l| l.starts_with("# ")), "{csv}");
        let (csv, _, trunc) = range_csv(&bars, &json!({"count": 1000}), 2, Some("X 1H")).unwrap();
        assert!(trunc && csv.contains("# truncated: showing 2 bars"), "{csv}");
    }
}

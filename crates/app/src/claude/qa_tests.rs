//! Regression tests for the deep-QA bug-fix pass. Each test is tagged with
//! the brief's item ids so the fix report maps 1:1 to code that proves it.

use super::control::iso;
use crate::drive::Driver;
use serde_json::{Value, json};

#[track_caller]
fn raw(d: &mut Driver, name: &str, args: Value) -> Value {
    let n = d.app.claude.answers.len();
    if let Some(r) = d.app.claude_tool(1, "r", &json!(1), name, &args) {
        return r;
    }
    d.wait(|a| a.claude.answers.len() > n);
    d.app.claude.answers[n].clone()
}

#[track_caller]
fn ok(d: &mut Driver, name: &str, args: Value) -> String {
    let r = raw(d, name, args);
    let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(!r["isError"].as_bool().unwrap_or(false), "{name} failed: {t}");
    t
}

#[track_caller]
fn data(d: &mut Driver, name: &str, args: Value) -> Value {
    serde_json::from_str(&ok(d, name, args)).unwrap()
}

#[track_caller]
fn fails(d: &mut Driver, name: &str, args: Value) -> String {
    let r = raw(d, name, args);
    let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    assert!(r["isError"].as_bool().unwrap_or(false), "{name} went through: {t}");
    t
}

/// A custom index reply may start with a note line ("Saved.", "Saved. No
/// match for: …") before the JSON board.
fn index_board_reply(text: &str) -> Value {
    let json = text.split_once('\n').map_or(text, |(_, j)| j);
    serde_json::from_str(json).unwrap_or_else(|e| panic!("index reply wasn't JSON ({e}): {text}"))
}

fn start(name: &str) -> Driver {
    let mut d = Driver::new(name);
    d.wait(|a| a.chart.bars.len() > 80);
    d
}

// ------------------------------------------------- CI-1 / CI-2 custom indices

#[test]
fn qa_custom_index_create_and_edit_keep_the_chart_and_delete_restores_it() {
    let mut d = start("qa-ci1");
    let before = d.app.chart.symbol.id.clone();
    // CI-1: create and edit must not hijack a chart that was on another symbol.
    ok(
        &mut d,
        "custom_index",
        json!({"action": "create", "name": "QA One", "symbols": ["AAPL", "NVDA"], "weighting": "equal"}),
    );
    assert_eq!(d.app.chart.symbol.id, before, "create hijacked the chart");
    ok(
        &mut d,
        "custom_index",
        json!({"action": "edit", "name": "QA One", "add": ["QQQ"]}),
    );
    assert_eq!(d.app.chart.symbol.id, before, "edit hijacked the chart");
    let custom = d.app.indices.defs[0].id();
    ok(&mut d, "custom_index", json!({"action": "open", "name": "QA One"}));
    assert_eq!(d.app.chart.symbol.id, custom);
    // CI-1: deleting the index shown restores the previous chart symbol.
    ok(&mut d, "custom_index", json!({"action": "delete", "name": "QA One"}));
    assert_eq!(d.app.chart.symbol.id, before);
    // Opening a stale CUSTOM:* id falls back instead of hanging on a dead symbol.
    d.app.open_symbol(sonicview_core::Symbol::bare("CUSTOM:GHOST"));
    assert!(!d.app.chart.symbol.id.starts_with("CUSTOM:"));
    assert!(!d.app.chart.symbol.id.is_empty());
}

#[test]
fn qa_index_member_toggle_rebuilds_consistently_and_keeps_old_toggle_rules() {
    let mut d = start("qa-ci2");
    let r = ok(
        &mut d,
        "custom_index",
        json!({"action": "create", "name": "QA Eq", "symbols": ["AAPL", "NVDA"], "weighting": "equal"}),
    );
    let board = index_board_reply(&r);
    assert!(board["value"].as_f64().is_some_and(|x| x > 0.0), "{r}");
    assert!(d.app.indices.defs.iter().any(|x| x.name == "QA Eq" && x.ready()));
    // CI-2/CI-4: unticking a member rebuilds the history for the new
    // composition (no stale 2-member history, value/day match the board),
    // and the last member can't be unticked.
    ok(
        &mut d,
        "custom_index",
        json!({"action": "exclude", "name": "QA Eq", "symbols": ["NVDA"]}),
    );
    let def = d.app.indices.defs.iter().find(|x| x.name == "QA Eq").unwrap();
    assert!(def.ready());
    assert_eq!(def.segments[0].members.len(), 1, "not rebuilt for the new composition");
    let last = &def.segments.last().unwrap().members;
    assert_eq!(last.len(), 1);
    assert!(last[0].contains("AAPL"), "{last:?}");
    let e = raw(
        &mut d,
        "custom_index",
        json!({"action": "exclude", "name": "QA Eq", "symbols": ["AAPL"]}),
    );
    assert!(e["isError"].as_bool().unwrap_or(false), "the last member stays");
    let r = ok(&mut d, "custom_index", json!({"action": "get", "name": "QA Eq"}));
    let v: Value = serde_json::from_str(&r).unwrap();
    assert!(v["value"].as_f64().is_some_and(|x| x > 0.0), "{r}");
}

// ------------------------------------------------- SET-1 / SET-2 settings

#[test]
fn qa_settings_validate_values_and_apply_nothing_on_error() {
    let mut d = start("qa-set1");
    ok(
        &mut d,
        "settings",
        json!({"action": "set", "chart": {"watermark": false, "show_volume": true}}),
    );
    assert!(!d.app.chart.style.watermark && d.app.chart.style.show_volume);
    // Valid chart half + invalid app half: neither is applied.
    let e = fails(
        &mut d,
        "settings",
        json!({"action": "set", "chart": {"show_volume": false, "precision": 3}, "app": {"symbol_logos": "yes"}}),
    );
    assert!(e.contains("symbol_logos"), "{e}");
    assert!(d.app.chart.style.show_volume, "chart was changed despite the error");
    assert_eq!(d.app.chart.style.precision, None);
    // Out-of-range and wrong-typed chart values get plain messages, not serde errors.
    for (patch, says) in [
        (json!({"precision": 99}), "precision must be a whole number"),
        (json!({"precision": "abc"}), "precision must be a whole number"),
        (json!({"line_width": 0}), "line_width must be a whole number"),
        (json!({"top_margin": -1}), "top_margin must be a whole number"),
        (json!({"show_body": "yes"}), "show_body must be true or false"),
        (json!({"pnf_reversal": 300}), "pnf_reversal must be a whole number"),
        (json!({"bogus": 1}), "chart has no \"bogus\""),
    ] {
        let e = fails(&mut d, "settings", json!({"action": "set", "chart": patch}));
        assert!(e.contains(says), "{patch}: {e}");
        assert!(!e.contains("invalid type"), "raw serde error leaked: {e}");
    }
    let e = fails(
        &mut d,
        "settings",
        json!({"action": "set", "app": {"alert_sound": {"volume": 150}}}),
    );
    assert!(e.contains("volume must be from 0 to 100"), "{e}");
    ok(
        &mut d,
        "settings",
        json!({"action": "set", "chart": {"watermark": true, "precision": 3, "line_width": 3}}),
    );
    assert!(d.app.chart.style.watermark);
    assert_eq!(d.app.chart.style.precision, Some(3));
    assert_eq!(d.app.chart.style.line_width, 3);
}

#[test]
fn qa_appearance_reset_restores_all_look_defaults() {
    use crate::chart::ChartStyle;
    let mut d = start("qa-set2");
    ok(
        &mut d,
        "settings",
        json!({"action": "set", "chart": {
            "watermark": false, "countdown": false, "color_on_prev_close": true,
            "show_ohlc": false, "show_title": false, "alert_tags": false,
            "gradient": true, "ext_price_label": false, "high_low_labels": true,
            "show_grid_horz": false, "price_only": true
        }}),
    );
    ok(&mut d, "appearance", json!({"action": "reset", "scope": "chart"}));
    let (got, def) = (&d.app.chart.style, ChartStyle::default());
    // BORDERLINE SET-2 decision: reset restores every look toggle to default.
    for (name, ok) in [
        ("watermark", got.watermark == def.watermark),
        ("countdown", got.countdown == def.countdown),
        (
            "color_on_prev_close",
            got.color_on_prev_close == def.color_on_prev_close,
        ),
        ("show_ohlc", got.show_ohlc == def.show_ohlc),
        ("show_title", got.show_title == def.show_title),
        ("alert_tags", got.alert_tags == def.alert_tags),
        ("gradient", got.gradient == def.gradient),
        ("ext_price_label", got.ext_price_label == def.ext_price_label),
        ("high_low_labels", got.high_low_labels == def.high_low_labels),
        ("show_grid_horz", got.show_grid_horz == def.show_grid_horz),
        ("price_only", got.price_only == def.price_only),
    ] {
        assert!(ok, "{name} not reset ({got:?})");
    }
}

// ------------------------------------------------- TPL-1 / PN-1

#[test]
fn qa_templates_star_without_kind_and_open_panel_has_no_alerts_log_tab() {
    let mut d = start("qa-tpl1");
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    ok(&mut d, "add_indicator", json!({"id": "macd"}));
    ok(
        &mut d,
        "templates",
        json!({"action": "save", "kind": "indicators", "name": "QA Momentum"}),
    );
    // TPL-1: star with no kind resolves the indicator template.
    ok(&mut d, "templates", json!({"action": "star", "name": "QA Momentum"}));
    let v = data(&mut d, "templates", json!({"action": "list"}));
    assert_eq!(v["indicators"][0]["in_top_bar"], true);
    ok(
        &mut d,
        "templates",
        json!({"action": "star", "name": "QA Momentum", "on": false}),
    );
    let v = data(&mut d, "templates", json!({"action": "list"}));
    assert_eq!(v["indicators"][0]["in_top_bar"], false);

    // PN-1: alerts is a right-side panel only; the removed log tab is not offered.
    let e = fails(&mut d, "open_panel", json!({"tab": "alerts"}));
    assert!(e.contains("No tab \"alerts\""), "{e}");
    assert!(!e.contains("Alerts,"), "alerts still listed as a bottom tab: {e}");
    let help = super::surface::help("open_panel").unwrap();
    assert!(
        !help.contains("alerts (log)") && !help.contains("paper, alerts"),
        "{help}"
    );
    ok(&mut d, "open_panel", json!({"side": "alerts"}));
    assert_eq!(d.app.layout.widget, Some(crate::shell::Widget::Alerts));
}

// ------------------------------------------------- AL-1 / AL-2 alerts

#[test]
fn qa_alerts_reject_bad_arguments_and_do_not_repeat_the_study_name() {
    use sonicview_engine::alerts::{Condition, Dir};
    let mut d = start("qa-al");
    for (args, says) in [
        (
            json!({"action": "create", "change_pct": -5}),
            "change_pct must be a positive",
        ),
        (
            json!({"action": "create", "change_pct": 5, "op": "crossing_up"}),
            "change_pct alert",
        ),
        (
            json!({"action": "create", "change_pct": 5, "op": "sideways"}),
            "change_pct alert",
        ),
        (
            json!({"action": "create", "value": 100, "op": "sideways"}),
            "isn't valid",
        ),
        (json!({"action": "create", "value": 100, "freq": "often"}), "freq"),
        (
            json!({"action": "create", "value": 100, "expires_days": 0}),
            "expires_days",
        ),
        (json!({"action": "create", "value": -5}), "price above zero"),
        (
            json!({"action": "create", "value": 100, "symbol": "NOPE:X"}),
            "Unknown symbol",
        ),
        (json!({"action": "create", "change_pct": 5, "bars": 0}), "bars must be"),
    ] {
        let e = fails(&mut d, "alerts", args.clone());
        assert!(e.contains(says), "{args}: {e}");
    }
    ok(
        &mut d,
        "alerts",
        json!({"action": "create", "change_pct": 5, "op": "up"}),
    );
    let last = |d: &Driver| {
        d.app
            .alerts
            .list
            .iter()
            .map(|(a, _)| a)
            .max_by_key(|a| a.id)
            .unwrap()
            .clone()
    };
    assert!(matches!(last(&d).condition, Condition::Move { dir: Dir::Up, pct, .. } if pct == 5.0));
    let price_id = last(&d).id;
    ok(
        &mut d,
        "alerts",
        json!({"action": "create", "value": 100, "op": "greater_than"}),
    );
    let id = last(&d).id;
    assert_eq!(id, price_id + 1);
    let e = fails(&mut d, "alerts", json!({"action": "move", "id": id, "price": 0}));
    assert!(e.contains("price must be above zero"), "{e}");

    // AL-2: an RSI plot alert's title must not read "RSI RSI ...".
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    d.wait(|a| {
        a.chart
            .studies
            .iter()
            .any(|s| s.meta().id == "rsi" && !s.inst.out.plots.is_empty())
    });
    ok(
        &mut d,
        "alerts",
        json!({"action": "create", "indicator": "RSI", "value": 70, "op": "crossing_up"}),
    );
    match &last(&d).condition {
        Condition::Plot { title, .. } => {
            assert!(!title.starts_with("RSI RSI"), "duplicated study name: {title}");
            assert!(title.contains("RSI"), "{title}");
        }
        c => panic!("expected plot alert, got {c:?}"),
    }
}

// ------------------------------------------------- PT-1/2, DR-1/2

#[test]
fn qa_paper_validation_and_drawing_colour_and_short_sizing() {
    use sonicview_series::Rgba;
    let mut d = start("qa-pt-dr");
    for (args, says) in [
        (
            json!({"action": "order", "side": "sideways", "qty": 1}),
            "side must be buy or sell",
        ),
        (
            json!({"action": "order", "side": "buy", "qty": 0}),
            "qty must be above zero",
        ),
        (
            json!({"action": "order", "side": "buy", "qty": -1}),
            "qty must be above zero",
        ),
        (
            json!({"action": "order", "side": "buy", "qty": "abc"}),
            "qty must be a number",
        ),
        (
            json!({"action": "order", "side": "buy", "qty": 1, "type": "limit"}),
            "limit order needs \"price\"",
        ),
        (
            json!({"action": "order", "side": "buy", "qty": 1, "type": "stoplimit", "price": 100}),
            "stop-limit order needs \"limit\"",
        ),
        (
            json!({"action": "account_settings", "leverage": 0}),
            "leverage must be from 1 to 100",
        ),
        (
            json!({"action": "account_settings", "leverage": 101}),
            "leverage must be from 1 to 100",
        ),
        (
            json!({"action": "account_settings", "commission": -1}),
            "commission must be from 0 to 100",
        ),
        (
            json!({"action": "account_settings", "commission": 101}),
            "commission must be from 0 to 100",
        ),
        (
            json!({"action": "account_settings", "slippage": -1}),
            "slippage must be from 0 to 10",
        ),
        (
            json!({"action": "account_settings", "slippage": 11}),
            "slippage must be from 0 to 10",
        ),
        (
            json!({"action": "account_settings", "capital": 0}),
            "capital has to be above zero",
        ),
    ] {
        let e = fails(&mut d, "paper_trading", args.clone());
        assert!(e.contains(says), "{args}: {e}");
    }
    let (before_leverage, before_comm, before_slip) = {
        let a = &d.app.paper.account;
        (a.leverage, a.commission_pct, a.slippage_pct)
    };
    ok(
        &mut d,
        "paper_trading",
        json!({"action": "account_settings", "leverage": 5, "commission": 0.25, "slippage": 0.05}),
    );
    assert_eq!(
        (
            d.app.paper.account.leverage,
            d.app.paper.account.commission_pct,
            d.app.paper.account.slippage_pct
        ),
        (5.0, 0.25, 0.05)
    );
    assert_ne!(before_leverage, 5.0);
    assert!(before_comm >= 0.0 && before_slip >= 0.0);
    ok(
        &mut d,
        "paper_trading",
        json!({"action": "order", "side": "buy", "qty": 0.001}),
    );

    // DR-1: invalid colours and out-of-range look values error plainly.
    let pt = |k: i64, p: &str| json!({"bars_ago": k, "price": p});
    for (bad, says) in [
        (
            json!({"tool": "trend_line", "points": [pt(20, "low"), pt(5, "high")], "color": "not-a-colour"}),
            "isn't a colour",
        ),
        (
            json!({"tool": "rectangle", "points": [pt(20, "low"), pt(5, "high")], "fill": "#12345"}),
            "isn't a colour",
        ),
        (
            json!({"tool": "trend_line", "points": [pt(20, "low"), pt(5, "high")], "width": 9}),
            "width must be from 1 to 4",
        ),
        (
            json!({"tool": "text", "points": [pt(5, "high")], "text": "x", "font_size": 5}),
            "font_size must be from 8 to 120",
        ),
    ] {
        let e = fails(&mut d, "drawings", json!({"action": "add", "drawings": [bad]}));
        assert!(e.contains(says), "{e}");
    }
    ok(
        &mut d,
        "drawings",
        json!({"action": "add", "drawings": [{
            "tool": "trend_line", "points": [pt(20, "low"), pt(5, "high")], "color": "#11223380"
        }]}),
    );
    assert_eq!(d.app.chart.drawings[0].style.color, Rgba(0x1122_3380));
    let list = ok(&mut d, "drawings", json!({"action": "list"}));
    assert!(list.contains("#11223380"), "alpha dropped from hex: {list}");

    // DR-2 (BORDERLINE): signed R:R for a short; target above entry is negative.
    ok(
        &mut d,
        "drawings",
        json!({"action": "add", "drawings": [{
            "tool": "short_position",
            "points": [pt(30, "100"), pt(20, "120"), pt(20, "110")],
            "sizing": {"account": 1000, "risk": 1, "risk_unit": "percent", "lot": 0}
        }]}),
    );
    let d0 = d.app.chart.drawings.last().unwrap();
    let j = super::more::style_json(d0);
    let z = &j["sizing"];
    assert_eq!(z["risk_reward"], json!(-2.0), "{z}");
    assert_eq!(z["risk_amount"], json!(10.0), "{z}");
    assert_eq!(z["reward_amount"], json!(-20.0), "{z}");
}

// ------------------------------------------------- CV-1 / CV-2 / CV-3

#[test]
fn qa_chart_view_reads_target_after_frames_and_validates_compare_and_replay() {
    let mut d = start("qa-cv");
    let n = d.app.chart.bars.len();
    let t40 = iso(d.app.chart.bars[n - 40].time);
    let t20 = iso(d.app.chart.bars[n - 20].time);
    // CV-1: after go_to the chart glides; a frame mid-glide must not make
    // `view` report the old position.
    let before = d.app.chart.view.right;
    ok(&mut d, "chart_view", json!({"action": "go_to", "from": t40, "to": t20}));
    let target = d.app.chart.view.right;
    let target_i1 = (target.floor() as usize).min(n - 1);
    assert!((target - before).abs() > 1.0);
    d.frame(vec![]);
    let v = ok(&mut d, "chart_view", json!({"action": "view"}));
    assert!(
        (d.app.chart.view.right - target).abs() < 1e-6,
        "view didn't land the glide: {}",
        d.app.chart.view.right
    );
    assert!(v.contains(&iso(d.app.chart.bars[target_i1].time)), "{v}");
    // Same for zoom, pan and reset after an intervening frame.
    for (args, label) in [
        (json!({"action": "zoom", "factor": 2.0}), "zoom"),
        (json!({"action": "pan", "bars": -15}), "pan"),
        (json!({"action": "reset"}), "reset"),
    ] {
        ok(&mut d, "chart_view", args);
        let (r, w) = (d.app.chart.view.right, d.app.chart.view.bar_w);
        d.frame(vec![]);
        ok(&mut d, "chart_view", json!({"action": "view"}));
        assert!(
            (d.app.chart.view.right - r).abs() < 1e-6 && (d.app.chart.view.bar_w - w).abs() < 1e-6,
            "{label} view drifted"
        );
    }
    // CV-2: replay step and speed are validated instead of clamped/ignored.
    let t30 = iso(d.app.chart.bars[n - 30].time);
    ok(&mut d, "replay", json!({"action": "start", "time": t30}));
    for (args, says) in [
        (
            json!({"action": "step", "bars": 0}),
            "bars must be a whole number from 1 to 1000",
        ),
        (
            json!({"action": "step", "bars": 1001}),
            "bars must be a whole number from 1 to 1000",
        ),
        (
            json!({"action": "step", "bars": 1.5}),
            "bars must be a whole number from 1 to 1000",
        ),
        (json!({"action": "play", "speed": "fast"}), "speed must be one of"),
    ] {
        let e = fails(&mut d, "replay", args.clone());
        assert!(e.contains(says), "{args}: {e}");
    }
    ok(&mut d, "replay", json!({"action": "step", "bars": 5}));
    ok(&mut d, "replay", json!({"action": "play", "speed": "0.3s"}));
    ok(&mut d, "replay", json!({"action": "stop"}));
    // CV-3: compare mode and symbol are validated.
    let e = fails(
        &mut d,
        "chart_view",
        json!({"action": "compare", "symbol": "BINANCE:SOLUSDT", "mode": "bogus"}),
    );
    assert!(e.contains("compare mode must be percent, scale or pane"), "{e}");
    let e = fails(&mut d, "chart_view", json!({"action": "compare", "mode": "pane"}));
    assert!(e.contains("compare needs \"symbol\""), "{e}");
    ok(
        &mut d,
        "chart_view",
        json!({"action": "compare", "symbol": "BINANCE:SOLUSDT", "mode": "pane"}),
    );
    assert!(d.app.chart.compares.iter().any(|c| c.symbol.id.contains("SOLUSDT")));
}

// ------------------------------------------------- OF-1/OF-2, SYM-2, MISC calendar

#[test]
fn qa_calendar_and_order_flow_validation_hold_and_corporate_none() {
    let mut d = start("qa-flow");
    for (args, says) in [
        (json!({"days": 0}), "days must be a whole number from 1 to 365"),
        (json!({"days": 366}), "days must be a whole number from 1 to 365"),
        (json!({"days": "x"}), "days must be a number"),
    ] {
        let e = fails(&mut d, "calendar", args.clone());
        assert!(e.contains(says), "{args}: {e}");
    }
    // SYM-2: a fund with no dividends/splits/earnings must not stay on
    // "Not loaded" once Corporate is answered (even when empty).
    ok(&mut d, "open_symbol", json!({"symbol": "AMEX:SPY"}));
    d.wait(|a| a.chart.symbol.id == "AMEX:SPY" && !a.chart.bars.is_empty());
    let mut last = Value::Null;
    for _ in 0..120 {
        let r = ok(&mut d, "calendar", json!({}));
        last = serde_json::from_str(&r).unwrap();
        if last.get("dividends").is_some() {
            break;
        }
        d.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(last.get("dividends").is_some(), "corporate never arrived: {last}");
    assert_eq!(last["dividends"], json!([]));
    assert_eq!(last["splits"], json!([]));
    assert_eq!(last["earnings"], json!([]));

    // OF-2: levels and group are validated against the actual choices.
    for (args, says) in [
        (
            json!({"action": "book", "levels": 0}),
            "levels must be a whole number from 1 to 100",
        ),
        (
            json!({"action": "book", "levels": 101}),
            "levels must be a whole number from 1 to 100",
        ),
        (
            json!({"action": "book", "levels": 1.5}),
            "levels must be a whole number from 1 to 100",
        ),
    ] {
        let e = fails(&mut d, "order_flow", args.clone());
        assert!(e.contains(says), "{args}: {e}");
    }
    let book = data(&mut d, "order_flow", json!({"action": "book", "levels": 5}));
    let choices = book["group_choices"].as_array().unwrap().clone();
    assert!(!choices.is_empty());
    let e = fails(
        &mut d,
        "order_flow",
        json!({"action": "delta", "group": 3.3333333, "levels": 5}),
    );
    assert!(e.contains("group_choices"), "{e}");
    ok(
        &mut d,
        "order_flow",
        json!({"action": "delta", "group": choices[0], "levels": 5}),
    );
    // OF-1: agent order-flow reads hold the feed open between calls.
    assert!(d.app.dom.held, "order flow read did not hold the feed");
    for (args, says) in [
        (
            json!({"action": "trades", "seconds": 0}),
            "seconds must be a whole number from 1 to 300",
        ),
        (
            json!({"action": "trades", "seconds": 301}),
            "seconds must be a whole number from 1 to 300",
        ),
    ] {
        let e = fails(&mut d, "order_flow", args.clone());
        assert!(e.contains(says), "{args}: {e}");
    }
    let t = data(&mut d, "order_flow", json!({"action": "trades", "seconds": 5}));
    assert!(t.is_object(), "{t}");
    assert_eq!(d.app.panics, 0);
}

// ------------------------------------------------- SYM-1 / SYM-3 / MISC-1 / MO-1

#[test]
fn qa_symbol_info_fx_and_oanda_and_seasonality_news_validation() {
    use sonicview_core::AssetKind;
    let mut d = start("qa-sym3");
    let info = data(&mut d, "symbol_info", json!({"symbol": "FX:EURUSD"}));
    assert_eq!(info["kind"], "forex");
    assert_eq!(info["trades_around_the_clock"], true);
    let session = info["session"].as_object().expect("FX has a session window");
    assert!(session.get("open_now").is_some());
    let opens = session["session_opens"]
        .as_str()
        .unwrap()
        .parse::<jiff::Timestamp>()
        .unwrap();
    let closes = session["session_closes"]
        .as_str()
        .unwrap()
        .parse::<jiff::Timestamp>()
        .unwrap();
    assert!(opens < closes, "{info}");
    assert!(session["next_change"].as_str().is_some());
    assert!(info["description"].as_str().unwrap().contains("Euro"), "{info}");

    // OANDA's bare description is replaced by the pair name.
    let mut s = sonicview_core::Symbol::bare("OANDA:EURUSD");
    s.kind = AssetKind::Forex;
    s.description = "OANDA".into();
    let facts = d.app.symbol_facts(&s);
    let v: Value = serde_json::from_str(facts["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_ne!(v["description"], "OANDA");
    let desc = v["description"].as_str().unwrap();
    assert!(desc.contains("Euro") && desc.contains("Dollar"), "{desc}");
    assert_eq!(v["trades_around_the_clock"], true);
    assert!(v["session"].is_object());

    // MISC-1: seasonality years and news count error instead of being ignored/clamped.
    let e = fails(&mut d, "seasonality", json!({"from_year": 2025, "to_year": 2024}));
    assert!(e.contains("from_year must not be after to_year"), "{e}");
    let e = fails(&mut d, "seasonality", json!({"from_year": 0}));
    assert!(e.contains("from_year must be a whole number from 1800 to 2200"), "{e}");
    for (n, says) in [
        (json!(0), "count must be a whole number from 1 to 50"),
        (json!(51), "count must be a whole number from 1 to 50"),
        (json!(1.5), "count must be a whole number from 1 to 50"),
        (json!("x"), "count must be a number"),
    ] {
        let e = fails(&mut d, "news", json!({"count": n}));
        assert!(e.contains(says), "{n}: {e}");
    }
}

#[test]
fn qa_market_overview_crypto_volume_sizing_and_small_prices() {
    use sonicview_data::overview::{Market, Sizing};
    let mut d = start("qa-mo1");
    ok(
        &mut d,
        "market_overview",
        json!({"action": "get", "market": "crypto", "top": 5}),
    );
    let (sym, board) = {
        let b = d.app.overview.boards.get_mut(&Market::Crypto).expect("crypto board");
        b.sizing = Sizing::Volume;
        b.members[0].price = 0.000_012_34;
        b.members[0].cap = 1e15;
        (b.members[0].symbol.id.clone(), b.sizing)
    };
    assert_eq!(board, Sizing::Volume);
    let r = ok(
        &mut d,
        "market_overview",
        json!({"action": "get", "market": "crypto", "top": 5}),
    );
    let v: Value = serde_json::from_str(&r).unwrap();
    assert_eq!(v["sized_by"], "24h volume", "{r}");
    assert_eq!(v["sizing_degraded"], false, "{r}");
    assert!(v["size_note"].as_str().unwrap().contains("24h volume"), "{r}");
    let row = v["largest"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["symbol"] == sym)
        .expect("tiny-price coin is largest by volume");
    let price = row["price"].as_f64().unwrap();
    assert!(
        (price - 0.000_012_34).abs() < 1e-12,
        "price lost its precision: {price}"
    );
    // Failed caps stay marked as degraded, not silently mixed with volume.
    d.app.overview.boards.get_mut(&Market::Crypto).unwrap().sizing = Sizing::Equal;
    let r = ok(
        &mut d,
        "market_overview",
        json!({"action": "get", "market": "crypto", "top": 5}),
    );
    let v: Value = serde_json::from_str(&r).unwrap();
    assert_eq!(v["sizing_degraded"], true, "{r}");
    assert!(
        v["sized_by"].as_str().unwrap().contains("market caps didn't load"),
        "{r}"
    );
    let e = fails(
        &mut d,
        "market_overview",
        json!({"action": "get", "market": "crypto", "top": 0}),
    );
    assert!(e.contains("top must be a whole number from 1 to 50"), "{e}");
}

// ------------------------------------------------- GB-1..4 / MISC-2

#[test]
fn qa_get_bars_counts_ranges_truncation_and_export_keeps_editor() {
    let mut d = start("qa-gb");
    for (args, says) in [
        (json!({"count": 0}), "count must be a whole number of at least 1"),
        (json!({"count": -2}), "count must be a whole number of at least 1"),
        (json!({"count": 1.5}), "count must be a whole number of at least 1"),
        (json!({"count": "x"}), "count must be a number"),
        (json!({"from": "not-a-date"}), "from isn't a date or time"),
        (json!({"to": "not-a-date"}), "to isn't a date or time"),
        (
            json!({"from": "2026-12-31", "to": "2026-01-01"}),
            "from must not be after to",
        ),
    ] {
        let e = fails(&mut d, "get_bars", args.clone());
        assert!(e.contains(says), "{args}: {e}");
    }
    // Uniform CSV: no "# symbol timeframe" header, on or off the chart.
    let csv = ok(&mut d, "get_bars", json!({"timeframe": "1W", "count": 5}));
    assert!(csv.starts_with("time,open,high,low,close,volume\n"), "{csv}");
    assert_eq!(csv.lines().count(), 6, "{csv}");
    assert!(!csv.lines().any(|l| l.starts_with('#')), "{csv}");
    // MISC-2 (BORDERLINE): text answers cap at 1000 bars and say so.
    let csv = ok(&mut d, "get_bars", json!({"count": 2000}));
    assert!(csv.contains("# truncated: showing 1000 bars"), "{csv}");
    assert_eq!(csv.lines().filter(|l| !l.starts_with('#')).count(), 1001);

    // GB-3: an error must name a real way to add a strategy.
    let e = fails(&mut d, "export", json!({"what": "trades", "file": "t.csv"}));
    assert!(e.contains("Add a strategy script first"), "{e}");
    assert!(!e.contains("add_script_to_chart"), "{e}");
    assert!(e.contains("indicator add"), "{e}");

    // GB-2: exporting never changes the Editor's open file.
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("view.pine"),
        "//@version=6\nindicator(\"View\")\nplot(close)\n",
    )
    .unwrap();
    ok(&mut d, "open_panel", json!({"tab": "editor", "file": "view.pine"}));
    assert_eq!(d.app.editor.doc().map(|x| x.key.clone()), Some("view.pine".into()));
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    d.wait(|a| {
        a.chart
            .studies
            .iter()
            .any(|s| s.meta().id == "rsi" && !s.inst.out.plots.is_empty())
    });
    let r = ok(
        &mut d,
        "export",
        json!({"what": "indicator", "name": "RSI", "file": "out/rsi.csv", "count": 5}),
    );
    assert!(r.contains("5 bars"), "{r}");
    assert_eq!(d.app.editor.doc().map(|x| x.key.clone()), Some("view.pine".into()));
    assert_eq!(
        std::fs::read_to_string(dir.join("out/rsi.csv"))
            .unwrap()
            .lines()
            .count(),
        6
    );
    // GB-4: count < 1 is refused by export too.
    for (what, extra) in [("indicator", json!({"name": "RSI"})), ("bars", json!({}))] {
        let mut a = json!({"what": what, "file": "out/bad.csv", "count": 0});
        if let Some(o) = a.as_object_mut() {
            o.extend(extra.as_object().cloned().unwrap_or_default());
        }
        let e = fails(&mut d, "export", a);
        assert!(e.contains("count must be a whole number of at least 1"), "{what}: {e}");
    }
}

// ------------------------------------------------- SS-1, SL-1/2/3

fn cross_script(d: &mut Driver) {
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("cross.pine"),
        "//@version=5\nstrategy(\"Cross\", overlay = true)\n\
         fast = input.int(5, \"Fast\", minval = 1)\nslow = input.int(20, \"Slow\", minval = 1)\n\
         f = ta.sma(close, fast)\ns = ta.sma(close, slow)\n\
         if ta.crossover(f, s)\n    strategy.entry(\"L\", strategy.long)\nif ta.crossunder(f, s)\n    strategy.close(\"L\")\n",
    )
    .unwrap();
}

#[test]
fn qa_strategy_settings_validation_and_walkforward_with_sharpe_and_small_mc() {
    let mut d = start("qa-sl-ss");
    cross_script(&mut d);
    ok(&mut d, "add_script_to_chart", json!({"file": "cross.pine"}));
    d.wait(|a| a.strategies.runs.iter().any(|r| !r.broker.trades.is_empty()));

    // SS-1: unknown keys, bad ranges and a missing file error; nothing stored on failure.
    let before = d.app.strategy_overrides("cross.pine");
    for (set, says) in [
        (json!({"leverage": 10}), "Unknown strategy setting"),
        (json!({"initial_capital": -5}), "initial_capital must be a number"),
        (json!({"initial_capital": 0}), "initial_capital must be a number"),
        (json!({"default_qty_type": "odd"}), "default_qty_type must be one of"),
        (
            json!({"commission_type": "per_share"}),
            "commission_type must be one of",
        ),
        (json!({"pyramiding": 1.5}), "pyramiding must be a whole number"),
        (json!({"pyramiding": -1}), "pyramiding must be a whole number"),
        (json!({"slippage": -1}), "slippage must be a whole number"),
        (json!({"default_qty_value": 0}), "default_qty_value must be a number"),
    ] {
        let e = fails(&mut d, "strategy_settings", json!({"set": set}));
        assert!(e.contains(says), "{set}: {e}");
    }
    assert_eq!(d.app.strategy_overrides("cross.pine"), before);
    let e = fails(
        &mut d,
        "strategy_settings",
        json!({"file": "missing.pine", "set": {"initial_capital": 1000}}),
    );
    assert!(e.contains("There's no strategy \"missing.pine\""), "{e}");
    let r = ok(
        &mut d,
        "strategy_settings",
        json!({"set": {"initial_capital": 25000, "commission_type": "percent", "commission_value": 0.05}}),
    );
    assert!(r.contains("25000"), "{r}");
    ok(&mut d, "strategy_settings", json!({"reset": true}));
    assert_eq!(d.app.strategy_overrides("cross.pine"), json!({}));

    // SL-1/SL-2: walk-forward scored with Sharpe on short intraday history:
    // monthly returns are too few, so the per-bar fallback must give finite
    // scores (otherwise every window's best_inputs is null).
    let r = ok(
        &mut d,
        "strategy_lab",
        json!({
            "action": "run", "mode": "walk_forward", "objective": "sharpe_ratio",
            "params": [
                {"input": "Fast", "from": 5, "to": 9, "step": 2},
                {"input": "Slow", "from": 20, "to": 24, "step": 2}
            ],
            "in_sample": 1000, "out_sample": 200, "trials": 9
        }),
    );
    let v: Value = serde_json::from_str(&r).unwrap();
    assert!(
        v["efficiency_pct"].as_f64().is_some_and(|x| x.is_finite()),
        "walk-forward efficiency_pct must be numeric: {r}"
    );
    let wins = v["windows"].as_array().expect("windows array");
    assert!(!wins.is_empty(), "{r}");
    assert!(
        wins.iter().any(|w| w["best_inputs"].is_object()),
        "every window unscored on Sharpe: {r}"
    );
    for w in wins {
        assert!(w.get("no_trades_in_window").is_some(), "{w}");
        assert!(w["best_inputs"].is_object() || w["no_trades_in_window"] == true, "{w}");
    }
    // The QA repro (default net-profit objective) also has numeric efficiency.
    let r = ok(
        &mut d,
        "strategy_lab",
        json!({
            "action": "run", "mode": "walk_forward",
            "params": [
                {"input": "Fast", "from": 5, "to": 9, "step": 2},
                {"input": "Slow", "from": 20, "to": 24, "step": 2}
            ],
            "in_sample": 1000, "out_sample": 200, "trials": 9
        }),
    );
    let v: Value = serde_json::from_str(&r).unwrap();
    assert!(v["efficiency_pct"].as_f64().is_some_and(|x| x.is_finite()), "{r}");
    assert!(v["out_of_sample_trades"].as_u64().is_some_and(|n| n > 0), "{r}");
    assert!(
        v["windows"]
            .as_array()
            .is_some_and(|w| w.iter().any(|x| x["best_inputs"].is_object())),
        "{r}"
    );
    // Too long a window errors clearly instead of reporting empty windows.
    let e = fails(
        &mut d,
        "strategy_lab",
        json!({"action": "run", "mode": "walk_forward", "in_sample": 999999, "out_sample": 200}),
    );
    assert!(e.contains("Not enough bars"), "{e}");

    // SL-3: small mc_runs runs (used to panic in clamp); 0 and huge error.
    let r = ok(
        &mut d,
        "strategy_lab",
        json!({"action": "run", "mode": "monte_carlo", "mc_runs": 5}),
    );
    let v: Value = serde_json::from_str(&r).unwrap();
    assert_eq!(v["runs"], 5, "{r}");
    for (n, says) in [
        (json!(0), "mc_runs must be a whole number from 1 to 100000"),
        (json!(-5), "mc_runs must be a whole number from 1 to 100000"),
        (json!(1.5), "mc_runs must be a whole number from 1 to 100000"),
        (json!(200000), "mc_runs must be a whole number from 1 to 100000"),
    ] {
        let e = fails(
            &mut d,
            "strategy_lab",
            json!({"action": "set", "mode": "monte_carlo", "mc_runs": n}),
        );
        assert!(e.contains(says), "{n}: {e}");
    }
}

// ------------------------------------------------- IND-1/2/3, SCR-1

#[test]
fn qa_indicators_empty_id_stale_values_and_adr_on_one_minute() {
    let mut d = start("qa-ind");
    let before = d.app.chart.studies.len();
    for (args, says) in [
        (json!({"id": ""}), "Which indicator?"),
        (json!({"id": "   "}), "Which indicator?"),
        (json!({"id": ""}), "Which indicator?"),
    ] {
        let e = fails(&mut d, "add_indicator", args);
        assert!(e.contains(says), "{e}");
    }
    assert_eq!(d.app.chart.studies.len(), before, "empty id added something");
    assert!(!d.app.chart.studies.iter().any(|s| s.meta().id == "vol24"));

    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("qa_ind.pine"),
        "//@version=6\nindicator(\"QA Script\")\nplot(close)\n",
    )
    .unwrap();
    ok(&mut d, "add_script_to_chart", json!({"file": "qa_ind.pine"}));
    d.wait(|a| {
        a.scripts.iter().any(|r| r.file == "qa_ind.pine" && r.uid.is_some())
            && a.chart.studies.iter().any(|s| {
                a.scripts
                    .iter()
                    .any(|r| r.uid == Some(s.uid) && r.file == "qa_ind.pine")
                    && !s.inst.out.plots.is_empty()
            })
    });
    let before = data(&mut d, "get_chart", json!({}));
    let st = before["studies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["script_file"] == "qa_ind.pine")
        .expect("QA Script study")
        .clone();
    assert!(
        st["latest_values"].as_object().is_some_and(|m| !m.is_empty()),
        "expected values before the error: {st}"
    );
    // IND-3: a script with an error must not keep showing stale latest_values.
    let run = d
        .app
        .scripts
        .iter_mut()
        .find(|r| r.file == "qa_ind.pine" && r.uid.is_some())
        .expect("QA Script run");
    run.error = Some("QA failure".into());
    let chart = data(&mut d, "get_chart", json!({}));
    let st = chart["studies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["script_file"] == "qa_ind.pine")
        .unwrap();
    assert_eq!(st["error"], "QA failure", "{st}");
    assert_eq!(st["latest_values"].as_object().map(|m| m.len()), Some(0), "{st}");

    // IND-2: ADR on a 1m chart is numeric immediately (uses daily bars).
    ok(&mut d, "set_timeframe", json!({"timeframe": "1m"}));
    assert_eq!(d.app.chart.tf.label(), "1m");
    ok(&mut d, "add_indicator", json!({"id": "adr"}));
    d.wait(|a| {
        a.chart.studies.iter().find(|s| s.meta().id == "adr").is_some_and(|s| {
            s.inst
                .out
                .plots
                .first()
                .and_then(|p| p.last())
                .is_some_and(|v| v.is_finite() && *v > 0.0)
        })
    });
    let adr = d.app.chart.studies.iter().find(|s| s.meta().id == "adr").unwrap();
    let vals = &adr.inst.out.plots[0];
    let first = vals.first().copied().unwrap_or(f64::NAN);
    assert!(
        first.is_finite() && first > 0.0,
        "ADR blank at the first 1m bar: {first}"
    );
}

#[test]
fn qa_screener_script_column_uses_declared_title_and_lists_universes() {
    let mut d = start("qa-scr");
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("qa_screen.pine"),
        "//@version=6\nindicator(\"QA Test Ind\")\nplot(close)\n",
    )
    .unwrap();
    ok(
        &mut d,
        "screener",
        json!({"action": "set", "script": {"file": "qa_screen.pine"}}),
    );
    ok(
        &mut d,
        "screener",
        json!({"action": "run", "universe": "Crypto majors", "timeframe": "1D"}),
    );
    let v = data(&mut d, "screener", json!({}));
    let name = v["scripts"][0]["name"].as_str().unwrap();
    assert!(name.starts_with("QA Test Ind"), "column used the filename: {name}");
    assert!(!name.starts_with("qa_screen"), "{name}");
    // SCR-1: an unknown universe names the watchlists and presets it knows.
    let e = fails(
        &mut d,
        "screener",
        json!({"action": "set", "universe": "No Such Universe"}),
    );
    assert!(e.contains("Watchlists:"), "{e}");
    assert!(e.contains("presets:"), "{e}");
}

// ------------------------------------------------- WS-1 / WS-2 / WL-1 / WL-2

#[test]
fn qa_workspaces_chart_counts_moves_and_watchlist_add_flag_delete() {
    let mut d = start("qa-ws-wl");
    // WS-1: a non-shown workspace reports the charts in its grid, not dormant ones.
    ok(&mut d, "chart_view", json!({"action": "layout", "charts": 4}));
    ok(&mut d, "chart_view", json!({"action": "activate", "chart": 2}));
    ok(&mut d, "add_indicator", json!({"id": "rsi"}));
    ok(&mut d, "chart_view", json!({"action": "activate", "chart": 1}));
    ok(&mut d, "chart_view", json!({"action": "layout", "charts": 1}));
    assert_eq!(d.app.chart_count(), 1);
    ok(&mut d, "workspaces", json!({"action": "new"}));
    let v = data(&mut d, "workspaces", json!({}));
    assert_eq!(v["workspaces"].as_array().unwrap().len(), 2);
    assert_eq!(v["workspaces"][0]["charts"], 1, "dormant charts counted: {v}");
    assert_eq!(v["workspaces"][0]["shown"], false);
    assert_eq!(v["workspaces"][1]["charts"], 1);
    // WS-2: moving a workspace to where it already is says so.
    let r = ok(&mut d, "workspaces", json!({"action": "move", "number": 1, "to": 1}));
    assert_eq!(r, "Already in place 1.");
    let r = ok(&mut d, "workspaces", json!({"action": "move", "number": 1, "to": 2}));
    assert_eq!(r, "Moved it to place 2.");

    // WL-2: adding only new symbols reports only what was added.
    let r = ok(
        &mut d,
        "watchlist",
        json!({"action": "create", "name": "QA List", "symbols": ["BTCUSDT"]}),
    );
    assert!(r.contains("BTCUSDT"), "{r}");
    let r = ok(
        &mut d,
        "watchlist",
        json!({"action": "add", "name": "QA List", "symbols": ["BTCUSDT", "ETHUSDT", "NOSUCHXYZ"]}),
    );
    assert!(r.contains("ETHUSDT"), "{r}");
    assert!(
        !r.contains("Added to QA List: BINANCE:BTCUSDT"),
        "claimed an already-present symbol was added: {r}"
    );
    assert!(r.contains("No match for: NOSUCHXYZ"), "{r}");
    let r = fails(
        &mut d,
        "watchlist",
        json!({"action": "add", "name": "QA List", "symbols": ["NOSUCHXYZ"]}),
    );
    assert!(r.contains("Nothing new was added"), "{r}");
    // Flagging the same colour twice says it didn't change; a different one does.
    ok(
        &mut d,
        "watchlist",
        json!({"action": "flag", "symbols": ["BTCUSDT"], "color": "red"}),
    );
    let r = fails(
        &mut d,
        "watchlist",
        json!({"action": "flag", "symbols": ["BTCUSDT"], "color": "red"}),
    );
    assert!(r.contains("Already flagged red"), "{r}");
    ok(
        &mut d,
        "watchlist",
        json!({"action": "flag", "symbols": ["BTCUSDT"], "color": "blue"}),
    );
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert!(
        l["flags"]["blue"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap().contains("BTCUSDT"))
    );

    // WL-1: switching from L3 to L2 remembers L3, so deleting L2 restores L3.
    for n in ["L1", "L2", "L3"] {
        ok(&mut d, "watchlist", json!({"action": "create", "name": n}));
    }
    ok(&mut d, "watchlist", json!({"action": "switch", "name": "L2"}));
    ok(&mut d, "watchlist", json!({"action": "delete", "name": "L2"}));
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert_eq!(
        l["open"]["name"], "L3",
        "deleting the open list didn't restore the previous one: {l}"
    );
    let active = l["lists"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["active"] == true)
        .unwrap();
    assert_eq!(active["name"], "L3");
}

// ------------------------------------------------- follow-up brief regressions

#[test]
fn qa_wl1_delete_restores_previously_open_watchlist() {
    let mut d = start("qa-wl1");
    // Repro: switch Crypto -> create QA WL (auto-opens) -> delete QA WL -> Crypto.
    ok(&mut d, "watchlist", json!({"action": "create", "name": "Crypto"}));
    ok(&mut d, "watchlist", json!({"action": "create", "name": "Commodities"}));
    ok(&mut d, "watchlist", json!({"action": "switch", "name": "Crypto"}));
    ok(
        &mut d,
        "watchlist",
        json!({"action": "create", "name": "QA WL", "symbols": ["BTCUSDT"]}),
    );
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert_eq!(l["open"]["name"], "QA WL");
    ok(&mut d, "watchlist", json!({"action": "delete", "name": "QA WL"}));
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert_eq!(l["open"]["name"], "Crypto", "{l}");

    // Same for a list created with no symbols.
    ok(&mut d, "watchlist", json!({"action": "create", "name": "QA Sec"}));
    ok(&mut d, "watchlist", json!({"action": "delete", "name": "QA Sec"}));
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert_eq!(l["open"]["name"], "Crypto", "{l}");

    // Deleting a non-active list leaves the active one alone.
    ok(&mut d, "watchlist", json!({"action": "delete", "name": "Commodities"}));
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert_eq!(l["open"]["name"], "Crypto", "{l}");

    // A list opened via screener to_watchlist restores the prior list on delete.
    ok(
        &mut d,
        "screener",
        json!({"action": "run", "universe": "Crypto majors", "timeframe": "1D"}),
    );
    ok(
        &mut d,
        "screener",
        json!({"action": "to_watchlist", "name": "Screen List", "top": 2}),
    );
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert_eq!(l["open"]["name"], "Screen List");
    ok(&mut d, "watchlist", json!({"action": "delete", "name": "Screen List"}));
    let l = data(&mut d, "watchlist", json!({"action": "list"}));
    assert_eq!(
        l["open"]["name"], "Crypto",
        "to_watchlist delete didn't restore prior: {l}"
    );

    // Deleting down to the only list leaves it active; deleting it is refused.
    while d.app.watchlists.len() > 1 {
        let name = d.app.watchlists[0].name.clone();
        ok(&mut d, "watchlist", json!({"action": "delete", "name": name}));
    }
    let only = d.app.watchlists[0].name.clone();
    let e = fails(&mut d, "watchlist", json!({"action": "delete", "name": only}));
    assert!(e.contains("only watchlist"), "{e}");
    assert_eq!(d.app.active_list, 0);
}

#[test]
fn qa_sym2_calendar_corporate_actions_and_states() {
    use sonicview_data::earnings::Earning;
    use sonicview_data::yahoo::Corporate;
    let mut d = start("qa-sym2");
    ok(&mut d, "open_symbol", json!({"symbol": "NASDAQ:AAPL"}));
    d.wait(|a| a.chart.symbol.id == "NASDAQ:AAPL" && !a.chart.bars.is_empty());
    let day = 86_400_000i64;
    let now = jiff::Timestamp::now().as_millisecond();
    let split_2020 = jiff::civil::date(2020, 8, 31)
        .to_zoned(jiff::tz::TimeZone::UTC)
        .unwrap()
        .timestamp()
        .as_millisecond();
    let sample = Corporate {
        dividends: vec![(now - 90 * day, 0.25), (now - 180 * day, 0.24)],
        splits: vec![(split_2020, 4.0)],
        earnings: vec![
            Earning {
                time: now - 30 * day,
                eps: Some(1.65),
                estimate: Some(1.63),
                surprise: Some(1.23),
            },
            Earning {
                time: now + 30 * day,
                eps: None,
                estimate: Some(2.91),
                surprise: None,
            },
        ],
        unavailable: None,
    };
    d.app.chart.corporate = Some(sample);
    let cal = data(&mut d, "calendar", json!({"days": 360}));
    let divs = cal["dividends"].as_array().expect("dividends array");
    assert_eq!(divs.len(), 2, "{cal}");
    assert!(divs.iter().any(|x| (x["amount"].as_f64().unwrap() - 0.25).abs() < 1e-9));
    let splits = cal["splits"].as_array().expect("splits array");
    assert!(
        splits
            .iter()
            .any(|x| { x["date"] == "2020-08-31" && (x["new_shares_per_old"].as_f64().unwrap() - 4.0).abs() < 1e-9 }),
        "{cal}"
    );
    let earnings = cal["earnings"].as_array().expect("earnings array");
    assert!(earnings.len() >= 2, "{cal}");
    assert!(
        earnings
            .iter()
            .any(|x| x["reported_eps"].as_f64() == Some(1.65) && x["estimate"].as_f64() == Some(1.63))
    );
    assert!(
        earnings
            .iter()
            .any(|x| x["upcoming"] == true && x["estimate"].as_f64() == Some(2.91))
    );
    assert!(
        cal.get("corporate").is_none(),
        "loaded data must not read as none: {cal}"
    );

    // Genuinely none (source answered, empty).
    d.app.chart.corporate = Some(Corporate::default());
    let cal = data(&mut d, "calendar", json!({"days": 360}));
    assert_eq!(cal["corporate"], "No dividends, splits or earnings for this symbol.");
    assert_eq!(cal["dividends"], json!([]));
    assert!(cal.get("corporate_unavailable").is_none(), "{cal}");

    // Provider failure with no data: explicit unavailable, never "none".
    d.app.chart.corporate = Some(Corporate {
        unavailable: Some("Yahoo is too slow to answer right now.".into()),
        ..Default::default()
    });
    let cal = data(&mut d, "calendar", json!({"days": 360}));
    let msg = cal["corporate"].as_str().unwrap();
    assert!(msg.starts_with("Unavailable:"), "{cal}");
    assert!(msg.contains("Yahoo is too slow"), "{cal}");
    assert!(!msg.to_lowercase().contains("no dividends"), "{cal}");
    assert!(
        cal["corporate_unavailable"]
            .as_str()
            .unwrap()
            .contains("Yahoo is too slow"),
        "{cal}"
    );

    // Partial failure: data that did arrive is still returned with the error.
    d.app.chart.corporate = Some(Corporate {
        dividends: vec![(now - 10 * day, 0.25)],
        unavailable: Some("earnings: Nasdaq didn't answer".into()),
        ..Default::default()
    });
    let cal = data(&mut d, "calendar", json!({"days": 360}));
    assert_eq!(cal["dividends"].as_array().unwrap().len(), 1, "{cal}");
    assert_eq!(cal["corporate_unavailable"], "earnings: Nasdaq didn't answer");
    assert!(cal.get("corporate").is_none(), "{cal}");

    // Waiting: while corporate actions are loading on a stock, calendar waits
    // for the Event instead of replying "none"; once it arrives it answers.
    d.app.chart.corporate = None;
    let n = d.app.claude.answers.len();
    let r = d.app.claude_tool(1, "r", &json!(1), "calendar", &json!({"days": 360}));
    if r.is_none() {
        assert!(
            d.app
                .claude
                .waiting
                .iter()
                .any(|w| matches!(w.wait, super::control::Wait::Corporate { .. })),
            "calendar didn't wait for corporate actions"
        );
        d.app.chart.corporate = Some(Corporate {
            dividends: vec![(now - 5 * day, 0.25)],
            ..Default::default()
        });
        d.app.poll_tool_waits();
        assert!(d.app.claude.answers.len() > n, "waiting calendar wasn't answered");
        let text = d.app.claude.answers.last().unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        let cal: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(cal["dividends"].as_array().unwrap().len(), 1, "{cal}");
    }
}

#[test]
fn qa_cv1_go_to_reply_matches_view_range() {
    let mut d = start("qa-cv1b");
    let reply = ok(
        &mut d,
        "chart_view",
        json!({"action": "go_to", "from": "2026-12-20", "to": "2026-12-22"}),
    );
    let view = ok(&mut d, "chart_view", json!({"action": "view"}));
    assert_eq!(reply, view, "go_to reply and view differ");
    assert!(reply.contains("2026-12-2"), "unexpected range: {reply}");
}

#[test]
fn qa_ind2_adr_reports_loading_then_becomes_numeric() {
    let mut d = start("qa-ind2b");
    ok(&mut d, "set_timeframe", json!({"timeframe": "1m"}));
    let adr = sonicview_series::builtins::by_id("adr").unwrap();
    // Add directly so no frame loads the daily feed between add and read.
    d.app.add_study(adr);
    // Immediately (before daily bars are in) values says loading, not blank.
    let r = d
        .app
        .tool_indicator(&json!({"action": "values", "name": "ADR 14", "count": 3}));
    let t = r["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        r["isError"].as_bool().unwrap_or(false),
        "values went through blank: {t}"
    );
    assert!(
        t.to_lowercase().contains("loading"),
        "not an explicit loading state: {t}"
    );
    // get_chart marks the study as loading with a note, not silent null values.
    let chart: Value = serde_json::from_str(&ok(&mut d, "get_chart", json!({}))).unwrap();
    let st = chart["studies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["title"].as_str().is_some_and(|t| t.starts_with("ADR")))
        .expect("ADR study in get_chart");
    assert_eq!(st["loading"], true, "{st}");
    assert!(st["loading_note"].as_str().unwrap().contains("loading"), "{st}");
    // Within a couple of seconds the daily bars land and values are numeric.
    d.wait(|a| {
        a.chart.studies.iter().find(|s| s.meta().id == "adr").is_some_and(|s| {
            s.inst
                .out
                .plots
                .first()
                .and_then(|p| p.last())
                .is_some_and(|v| v.is_finite() && *v > 0.0)
        })
    });
    let csv = ok(
        &mut d,
        "indicator",
        json!({"action": "values", "name": "ADR 14", "count": 3}),
    );
    let rows: Vec<&str> = csv.lines().skip(1).collect();
    assert_eq!(rows.len(), 3, "{csv}");
    assert!(
        rows.iter().all(|l| {
            l.split(',')
                .nth(1)
                .and_then(|v| v.parse::<f64>().ok())
                .is_some_and(|v| v > 0.0)
        }),
        "{csv}"
    );
    let chart: Value = serde_json::from_str(&ok(&mut d, "get_chart", json!({}))).unwrap();
    let st = chart["studies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["title"].as_str().is_some_and(|t| t.starts_with("ADR")))
        .unwrap();
    assert_eq!(st["loading"], false, "{st}");
    assert!(
        st["latest_values"]["ADR"]
            .as_str()
            .and_then(|v| v.replace(',', "").parse::<f64>().ok())
            .is_some_and(|v| v > 0.0),
        "{st}"
    );

    // Re-add cycle: with the daily history already on the chart, an
    // immediate values call must still never return blank rows — either a
    // loading error or numeric rows; after a moment numeric.
    ok(&mut d, "remove_from_chart", json!({"name": "ADR 14"}));
    for round in 0..2 {
        ok(&mut d, "add_indicator", json!({"id": "adr"}));
        let immediate = raw(
            &mut d,
            "indicator",
            json!({"action": "values", "name": "ADR 14", "count": 3}),
        );
        let t = immediate["content"][0]["text"].as_str().unwrap_or("");
        if immediate["isError"].as_bool().unwrap_or(false) {
            assert!(
                t.to_lowercase().contains("loading"),
                "round {round}: unexpected error: {t}"
            );
        } else {
            let rows: Vec<&str> = t.lines().skip(1).collect();
            assert_eq!(rows.len(), 3, "round {round}: {t}");
            assert!(
                rows.iter().all(|l| l
                    .split(',')
                    .nth(1)
                    .and_then(|v| v.parse::<f64>().ok())
                    .is_some_and(|v| v > 0.0)),
                "round {round}: blank rows: {t}"
            );
        }
        d.wait(|a| {
            a.chart.studies.iter().find(|s| s.meta().id == "adr").is_some_and(|s| {
                s.inst
                    .out
                    .plots
                    .first()
                    .and_then(|p| p.last())
                    .is_some_and(|v| v.is_finite() && *v > 0.0)
                    && a.study_loading_note(s).is_none()
            })
        });
        let csv = ok(
            &mut d,
            "indicator",
            json!({"action": "values", "name": "ADR 14", "count": 3}),
        );
        assert!(
            csv.lines().skip(1).all(|l| l
                .split(',')
                .nth(1)
                .and_then(|v| v.parse::<f64>().ok())
                .is_some_and(|v| v > 0.0)),
            "round {round}: {csv}"
        );
        if round == 0 {
            ok(&mut d, "remove_from_chart", json!({"name": "ADR 14"}));
        }
    }
}

/// Live check for SYM-2: AAPL on a real feed returns actual dividends,
/// the 2020 4:1 split and earnings rows from the Calendar tool.
#[test]
#[ignore = "live network: fetches AAPL corporate actions from Yahoo/Nasdaq"]
fn live_calendar_shows_aapl_corporate_actions() {
    let mut d = Driver::live("qa-live-sym2");
    ok(&mut d, "open_symbol", json!({"symbol": "NASDAQ:AAPL"}));
    d.wait(|a| a.chart.symbol.id == "NASDAQ:AAPL" && !a.chart.bars.is_empty());
    let cal = data(&mut d, "calendar", json!({"days": 360}));
    let divs = cal["dividends"].as_array().expect("dividends");
    assert!(!divs.is_empty(), "{cal}");
    let splits = cal["splits"].as_array().expect("splits");
    assert!(
        splits
            .iter()
            .any(|s| s["date"] == "2020-08-31" && (s["new_shares_per_old"].as_f64().unwrap() - 4.0).abs() < 1e-9),
        "{cal}"
    );
    let earnings = cal["earnings"].as_array().expect("earnings");
    assert!(earnings.len() >= 2, "{cal}");
    assert!(earnings.iter().any(|e| e["reported_eps"].is_number()), "{cal}");
    assert!(earnings.iter().any(|e| e["upcoming"] == true), "{cal}");
    assert!(cal.get("corporate_unavailable").is_none(), "{cal}");
    assert!(cal.get("corporate").is_none(), "{cal}");
}

// ------------------------------------------------- follow-up #3: CI-3/CI-4/EDIT-1

fn check_index_board(b: &Value, label: &str) {
    let members = b["members"]
        .as_array()
        .unwrap_or_else(|| panic!("{label}: no members in {b}"));
    let (mut ws, mut acc) = (0.0, 0.0);
    for m in members {
        if m.get("left_out").is_some() {
            continue;
        }
        let w = m["weight_pct"].as_f64().unwrap_or(0.0);
        let ch = m["day_change_pct"].as_f64();
        if w > 0.0 {
            ws += w;
            if let Some(ch) = ch.filter(|c| c.is_finite()) {
                acc += w * ch;
            }
        }
    }
    assert!((ws - 100.0).abs() < 0.05, "{label}: weights sum {ws} in {b}");
    let day = b["day_change_pct"].as_f64().unwrap_or(f64::NAN);
    assert!(
        (day - acc / ws).abs() <= 0.02,
        "{label}: day_change {day} != weighted member average {} in {b}",
        acc / ws
    );
    assert!(
        b["value"].as_f64().is_some_and(|v| v.is_finite() && v > 0.0),
        "{label}: bad value in {b}"
    );
}

fn same_value(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.02_f64.max(a.abs().max(b.abs()) * 1e-9)
}

#[test]
fn qa_ci4_edit_exclude_include_rebalance_recompute_value_and_day() {
    let mut d = start("qa-ci4");
    let r = ok(
        &mut d,
        "custom_index",
        json!({"action": "create", "name": "QA Y", "symbols": ["NASDAQ:AAPL", "NASDAQ:MSFT"], "weighting": "equal"}),
    );
    let b0 = index_board_reply(&r);
    check_index_board(&b0, "create");
    let v0 = b0["value"].as_f64().unwrap();

    // edit add through the lookups path: reply waits for the full rebuild.
    let r = ok(
        &mut d,
        "custom_index",
        json!({"action": "edit", "name": "QA Y", "add": ["NASDAQ:NVDA"]}),
    );
    let b1 = index_board_reply(&r);
    assert_eq!(b1["members"].as_array().unwrap().len(), 3, "{r}");
    check_index_board(&b1, "edit add");
    let v1 = b1["value"].as_f64().unwrap();
    assert!(!same_value(v1, v0), "edit left the stale 2-member value {v0} in {r}");
    let fresh = index_board_reply(&ok(
        &mut d,
        "custom_index",
        json!({"action": "create", "name": "QA Y Fresh", "symbols": ["NASDAQ:AAPL", "NASDAQ:MSFT", "NASDAQ:NVDA"], "weighting": "equal"}),
    ));
    assert!(
        same_value(v1, fresh["value"].as_f64().unwrap()),
        "edit rebuilt to {} but fresh create is {}",
        v1,
        fresh["value"]
    );
    // get / list / compare all agree with the edit reply.
    let g: Value = serde_json::from_str(&ok(&mut d, "custom_index", json!({"action": "get", "name": "QA Y"}))).unwrap();
    assert!(same_value(g["value"].as_f64().unwrap(), v1), "{g}");
    assert_eq!(g["day_change_pct"], b1["day_change_pct"], "{g}");
    let list: Value = data(&mut d, "custom_index", json!({"action": "list"}));
    let row = list.as_array().unwrap().iter().find(|x| x["name"] == "QA Y").unwrap();
    assert!(same_value(row["value"].as_f64().unwrap(), v1), "{list}");
    let cmp: Value = data(&mut d, "custom_index", json!({"action": "compare"}));
    let row = cmp.as_array().unwrap().iter().find(|x| x["name"] == "QA Y").unwrap();
    assert!(same_value(row["value"].as_f64().unwrap(), v1), "{cmp}");
    assert_eq!(row["day_change_pct"], b1["day_change_pct"], "{cmp}");

    // exclude → include → rebalance stay consistent and weighted.
    let r = ok(
        &mut d,
        "custom_index",
        json!({"action": "exclude", "name": "QA Y", "symbols": ["NASDAQ:NVDA"]}),
    );
    let b2 = index_board_reply(&r);
    check_index_board(&b2, "exclude");
    assert!(same_value(b2["value"].as_f64().unwrap(), v0), "{r} vs {v0}");
    let r = ok(
        &mut d,
        "custom_index",
        json!({"action": "include", "name": "QA Y", "symbols": ["NASDAQ:NVDA"]}),
    );
    let b3 = index_board_reply(&r);
    check_index_board(&b3, "include");
    assert!(same_value(b3["value"].as_f64().unwrap(), v1), "{r} vs {v1}");
    let r = ok(&mut d, "custom_index", json!({"action": "rebalance", "name": "QA Y"}));
    let b4 = index_board_reply(&r);
    check_index_board(&b4, "rebalance");
    let g: Value = serde_json::from_str(&ok(&mut d, "custom_index", json!({"action": "get", "name": "QA Y"}))).unwrap();
    assert!(
        same_value(g["value"].as_f64().unwrap(), b4["value"].as_f64().unwrap()),
        "{g} vs {r}"
    );
    assert_eq!(g["day_change_pct"], b4["day_change_pct"], "{g}");

    // A stale live quote from the old weights must not leak into the reply:
    // changing membership drops it, so the rebuilt board value is shown.
    let r = ok(
        &mut d,
        "custom_index",
        json!({"action": "create", "name": "QA Quote", "symbols": ["NASDAQ:AAPL", "NASDAQ:MSFT"], "weighting": "equal"}),
    );
    let _ = r;
    let ticker = d
        .app
        .indices
        .by_ticker("QAQUOTE")
        .or_else(|| d.app.indices.by_ticker("QA_QUOTE"))
        .map(|x| x.ticker.clone())
        .unwrap_or_else(|| {
            d.app
                .indices
                .defs
                .iter()
                .find(|x| x.name == "QA Quote")
                .unwrap()
                .ticker
                .clone()
        });
    let key = format!("CUSTOM:{ticker}");
    d.app.quotes.insert(key.clone(), (999_999_999.0, 1.0));
    let was_demo = d.app.demo;
    d.app.demo = false;
    let resp = d
        .app
        .tool_custom_index(
            (1, "r", &json!(1)),
            &json!({"action": "exclude", "name": "QA Quote", "symbols": ["NASDAQ:MSFT"]}),
        )
        .expect("settled exclude answers now");
    d.app.demo = was_demo;
    let text = resp["content"][0]["text"].as_str().unwrap();
    let b = index_board_reply(text);
    let v = b["value"].as_f64().unwrap();
    assert!(v < 10_000_000.0, "stale live quote survived the edit: {v}");
    assert!(
        same_value(
            v,
            data(&mut d, "custom_index", json!({"action": "get", "name": "QA Quote"}))["value"]
                .as_f64()
                .unwrap()
        ),
        "{b}"
    );
}

#[test]
fn qa_edit1_script_tooling_keeps_editor_open_file() {
    let mut d = start("qa-edit1");
    let dir = d.app.scripts_dir();
    std::fs::create_dir_all(dir.join("_qa3")).unwrap();
    std::fs::write(
        dir.join("_qa3/ind.pine"),
        "//@version=6\nindicator(\"QA Script\")\nplot(close)\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("_qa3/dbg.pine"),
        "//@version=6\nindicator(\"QA Dbg\")\nx = close\nplot(x)\n",
    )
    .unwrap();
    std::fs::write(dir.join("_qa3/ind.ts"), "indicator(\"QA TS\")\nplot(close)\n").unwrap();
    std::fs::write(
        dir.join("_qa3/keep.pine"),
        "//@version=6\nindicator(\"Keep\")\nplot(close)\n",
    )
    .unwrap();

    // With no file open, script tooling leaves the Editor alone.
    let opening = |d: &mut Driver| -> Option<String> {
        let r = raw(d, "get_chart", json!({}));
        serde_json::from_str::<Value>(r["content"][0]["text"].as_str().unwrap()).unwrap()["editor_file"]
            .as_str()
            .map(str::to_string)
    };
    assert_eq!(opening(&mut d), None);
    let _ = raw(&mut d, "check_script", json!({"file": "_qa3/ind.pine"}));
    let _ = raw(&mut d, "check_script", json!({"file": "_qa3/dbg.pine"}));
    let _ = raw(&mut d, "check_script", json!({"file": "_qa3/ind.ts"}));
    assert_eq!(opening(&mut d), None, "check_script opened the Editor");
    ok(&mut d, "debug_script", json!({"file": "_qa3/dbg.pine", "count": 2}));
    assert_eq!(opening(&mut d), None, "debug_script opened the Editor");
    let indicator = |d: &mut Driver, a: Value| -> String {
        let (name, args) = super::surface::route("indicator", &a);
        let r = raw(d, &name, args);
        let t = r["content"][0]["text"].as_str().unwrap_or("").to_string();
        assert!(!r["isError"].as_bool().unwrap_or(false), "indicator failed: {t}");
        t
    };
    indicator(&mut d, json!({"action": "add", "file": "_qa3/ind.pine"}));
    d.wait(|a| a.scripts.iter().any(|r| r.file == "_qa3/ind.pine" && r.uid.is_some()));
    assert_eq!(opening(&mut d), None, "indicator add opened the Editor");
    indicator(&mut d, json!({"action": "remove", "name": "_qa3/ind.pine"}));
    assert_eq!(opening(&mut d), None, "indicator remove opened the Editor");

    // With a file open, none of them changes it either; only opening a file
    // in the Editor does.
    let (name, args) = super::surface::route("open_panel", &json!({"tab": "editor", "file": "_qa3/keep.pine"}));
    ok(&mut d, &name, args);
    assert_eq!(opening(&mut d), Some("_qa3/keep.pine".into()));
    let _ = raw(&mut d, "check_script", json!({"file": "_qa3/ind.pine"}));
    let _ = raw(&mut d, "check_script", json!({"file": "_qa3/ind.ts"}));
    ok(&mut d, "debug_script", json!({"file": "_qa3/dbg.pine", "count": 2}));
    indicator(&mut d, json!({"action": "add", "file": "_qa3/ind.pine"}));
    d.wait(|a| a.scripts.iter().any(|r| r.file == "_qa3/ind.pine" && r.uid.is_some()));
    indicator(&mut d, json!({"action": "remove", "name": "_qa3/ind.pine"}));
    assert_eq!(
        opening(&mut d),
        Some("_qa3/keep.pine".into()),
        "script tooling switched the Editor file"
    );
}

/// Live verification for CI-3/CI-4 on real Yahoo data: equal-weight
/// late-listing baskets no longer explode, edits rebuild and agree, and
/// free-float is untouched.
#[test]
#[ignore = "live network: fetches US stock history and fundamentals"]
fn live_ci3_ci4_equal_indices() {
    let mut d = Driver::live("qa-live-ci3");
    let board = |d: &mut Driver, a: Value| -> Value {
        let r = ok(d, "custom_index", a);
        index_board_reply(&r)
    };
    let b = board(
        &mut d,
        json!({"action": "create", "name": "QA MS NV", "symbols": ["NASDAQ:MSFT", "NASDAQ:NVDA"], "weighting": "equal"}),
    );
    let v = b["value"].as_f64().unwrap();
    println!("MSFT+NVDA equal = {v}");
    assert!((2e6..=4e6).contains(&v), "{b}");
    check_index_board(&b, "live MSFT+NVDA");

    let b = board(
        &mut d,
        json!({"action": "create", "name": "QA MS AM", "symbols": ["NASDAQ:MSFT", "NASDAQ:AMZN"], "weighting": "equal"}),
    );
    let v = b["value"].as_f64().unwrap();
    println!("MSFT+AMZN equal = {v}");
    assert!((2e6..=4e6).contains(&v), "{b}");

    let b2 = board(
        &mut d,
        json!({"action": "create", "name": "QA Y", "symbols": ["NASDAQ:AAPL", "NASDAQ:MSFT"], "weighting": "equal"}),
    );
    let v0 = b2["value"].as_f64().unwrap();
    println!("AAPL+MSFT equal = {v0}");
    assert!((1.0e6..=1.5e6).contains(&v0), "{b2}");
    check_index_board(&b2, "live 2-member");

    let b3 = board(
        &mut d,
        json!({"action": "edit", "name": "QA Y", "add": ["NASDAQ:NVDA"]}),
    );
    let v1 = b3["value"].as_f64().unwrap();
    println!("AAPL+MSFT+NVDA equal after edit = {v1}");
    assert!((1.5e6..=3e6).contains(&v1), "{b3}");
    check_index_board(&b3, "live edit");
    assert!((v1 - v0).abs() > 1000.0, "edit stayed stale {v0}");
    let fresh = board(
        &mut d,
        json!({"action": "create", "name": "QA Y Fresh", "symbols": ["NASDAQ:AAPL", "NASDAQ:MSFT", "NASDAQ:NVDA"], "weighting": "equal"}),
    );
    assert!(
        (fresh["value"].as_f64().unwrap() - v1).abs() <= v1.abs() * 0.002,
        "edit {v1} vs fresh {}",
        fresh["value"]
    );
    let get: Value =
        serde_json::from_str(&ok(&mut d, "custom_index", json!({"action": "get", "name": "QA Y"}))).unwrap();
    println!("get after edit = {} day {}", get["value"], get["day_change_pct"]);
    assert!((get["value"].as_f64().unwrap() - v1).abs() <= v1.abs() * 0.002, "{get}");

    let b = board(
        &mut d,
        json!({"action": "create", "name": "QA FF", "symbols": ["NASDAQ:AAPL", "NASDAQ:MSFT", "NASDAQ:NVDA"], "weighting": "free_float"}),
    );
    let vf = b["value"].as_f64().unwrap();
    println!("AAPL+MSFT+NVDA free_float = {vf}");
    assert!((1.2e6..=2.2e6).contains(&vf), "{b}");
}

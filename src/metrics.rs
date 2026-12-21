use serde::Deserialize;
use std::time::Duration;

// ------------------------------------------------------------------ State

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Offline = 0,
    Idle,
    Reading,
    Generating,
    Loading,
}

#[derive(Clone)]
pub(crate) struct Summary {
    pub(crate) state: State,
    pub(crate) pp: f64,
    pub(crate) tg: f64,
    pub(crate) pp_live: bool,
    pub(crate) tg_live: bool,
    pub(crate) model: String,
    pub(crate) gpu: String,
    pub(crate) phase: String,
    /// When the poller last stored a value; the UI watchdog uses this to
    /// notice a dead or stuck poller thread.
    pub(crate) updated_at: std::time::Instant,
}

impl Default for Summary {
    fn default() -> Self {
        Self {
            state: State::Offline,
            pp: 0.0,
            tg: 0.0,
            pp_live: false,
            tg_live: false,
            model: String::new(),
            gpu: String::new(),
            phase: String::new(),
            updated_at: std::time::Instant::now(),
        }
    }
}

/// Server target shared with the poller thread.
#[derive(Clone)]
pub(crate) struct ServerCfg {
    pub(crate) host: String,
    pub(crate) port: u16,
}

// ------------------------------------------------------------------ JSON

#[derive(Deserialize)]
pub(crate) struct Metrics {
    live: Option<Live>,
    engine: Option<Engine>,
    requests: Option<Vec<Request>>,
    hardware: Option<Hardware>,
}

#[derive(Deserialize)]
struct Live {
    state: Option<String>,
    model: Option<String>,
    #[allow(dead_code)]
    queued: Option<i64>,
    phase: Option<String>,
    prefill_tok_s_mean: Option<f64>,
    tok_s: Option<f64>,
}

#[derive(Deserialize)]
struct Engine {
    model: Option<String>,
}

#[derive(Deserialize)]
struct Request {
    prompt_tokens: Option<i64>,
    reused: Option<i64>,
    prompt_ms: Option<f64>,
    decode_tok_s: Option<f64>,
}

#[derive(Deserialize)]
struct Hardware {
    gpus: Option<Vec<Gpu>>,
}

#[derive(Deserialize)]
struct Gpu {
    util: Option<i64>,
    temp: Option<i64>,
}

// ------------------------------------------------------------------ Poller

pub(crate) fn fetch_metrics(cfg: &ServerCfg) -> Result<Metrics, String> {
    let url = format!("http://{}:{}/metrics", cfg.host, cfg.port);
    let body = ureq::get(&url)
        .timeout(Duration::from_secs(3))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

pub(crate) fn summarize(m: &Metrics) -> Summary {
    let mut s = Summary::default();

    let state_str = m
        .live
        .as_ref()
        .and_then(|l| l.state.as_deref())
        .unwrap_or("idle");
    s.state = match state_str {
        "reading" => State::Reading,
        "generating" => State::Generating,
        "loading" => State::Loading,
        _ => State::Idle,
    };

    s.model = m
        .engine
        .as_ref()
        .and_then(|e| e.model.as_deref())
        .or_else(|| m.live.as_ref().and_then(|l| l.model.as_deref()))
        .unwrap_or("")
        .to_string();

    s.phase = m
        .live
        .as_ref()
        .and_then(|l| l.phase.as_deref())
        .unwrap_or("")
        .to_string();

    if let Some(live) = &m.live {
        if s.state == State::Reading {
            if let Some(v) = live.prefill_tok_s_mean {
                if v > 0.0 {
                    s.pp = v;
                    s.pp_live = true;
                }
            }
        }
        if s.state == State::Generating {
            if let Some(v) = live.tok_s {
                if v >= 0.0 {
                    s.tg = v;
                    s.tg_live = true;
                }
            }
        }
    }

    if !s.pp_live {
        if let Some(reqs) = &m.requests {
            for r in reqs {
                let prompt = r.prompt_tokens.unwrap_or(0);
                let reused = r.reused.unwrap_or(0);
                let readn = prompt - reused;
                if let Some(ms) = r.prompt_ms {
                    // Any request that really read tokens is history, however
                    // small the read: cache-heavy traffic must still show a
                    // rate instead of the em-dash placeholder.
                    if ms > 0.0 && readn > 0 {
                        s.pp = readn as f64 / (ms / 1000.0);
                        break;
                    }
                }
            }
        }
    }

    if !s.tg_live {
        if let Some(reqs) = &m.requests {
            for r in reqs {
                if let Some(v) = r.decode_tok_s {
                    s.tg = v;
                    break;
                }
            }
        }
    }

    if let Some(hw) = &m.hardware {
        if let Some(gpus) = &hw.gpus {
            if let Some(g0) = gpus.first() {
                match (g0.util, g0.temp) {
                    (Some(u), Some(t)) => s.gpu = format!("{}% · {}°C", u, t),
                    (Some(u), None) => s.gpu = format!("{}%", u),
                    _ => {}
                }
            }
        }
    }

    s
}

pub(crate) fn fmt_rate(v: f64, have: bool) -> String {
    if !have {
        return "—".to_string();
    }
    if v >= 10000.0 {
        format!("{:.0}k", v / 1000.0)
    } else if v >= 1000.0 {
        format!("{:.1}k", v / 1000.0)
    } else if v >= 10.0 {
        format!("{:.0}", v)
    } else {
        format!("{:.1}", v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(json: &str) -> Metrics {
        serde_json::from_str(json).expect("fixture parses")
    }

    #[test]
    fn fmt_rate_picks_the_right_precision() {
        assert_eq!(fmt_rate(0.0, false), "—");
        assert_eq!(fmt_rate(0.4, true), "0.4");
        assert_eq!(fmt_rate(999.4, true), "999");
        assert_eq!(fmt_rate(6300.0, true), "6.3k");
        assert_eq!(fmt_rate(12345.0, true), "12k");
        assert_eq!(fmt_rate(10000.0, true), "10k");
    }

    #[test]
    fn summarize_prefers_live_prefill_while_reading() {
        let m = metrics(
            r#"{"live":{"state":"reading","prefill_tok_s_mean":1234.5,"tok_s":7.0},
                "requests":[{"prompt_tokens":900,"reused":0,"prompt_ms":100.0,
                             "decode_tok_s":5.0}]}"#,
        );
        let s = summarize(&m);
        assert_eq!(s.state, State::Reading);
        assert!(s.pp_live);
        assert_eq!(s.pp, 1234.5);
        // tg is not live while reading, so it falls back to the request list.
        assert!(!s.tg_live);
        assert_eq!(s.tg, 5.0);
    }

    #[test]
    fn summarize_falls_back_to_first_qualifying_request() {
        let m = metrics(
            r#"{"live":{"state":"idle"},"requests":[
                {"prompt_tokens":600,"reused":200,"prompt_ms":0.0},
                {"prompt_tokens":900,"reused":100,"prompt_ms":200.0},
                {"prompt_tokens":9999,"reused":9000,"prompt_ms":50.0}]}"#,
        );
        let s = summarize(&m);
        // 900-100 = 800 real tokens over 0.2 s -> 4000 tok/s.
        assert_eq!(s.pp, 4000.0);
        assert!(!s.pp_live);
    }

    #[test]
    fn summarize_tg_takes_first_decode_value() {
        let m = metrics(
            r#"{"live":{"state":"generating"},
                "requests":[{"decode_tok_s":null},{"decode_tok_s":42.5}]}"#,
        );
        let s = summarize(&m);
        assert_eq!(s.tg, 42.5);
    }

    #[test]
    fn summarize_gpu_format() {
        let m = metrics(r#"{"hardware":{"gpus":[{"util":37,"temp":61},{"util":9,"temp":50}]}}"#);
        assert_eq!(summarize(&m).gpu, "37% · 61°C");
        let m2 = metrics(r#"{"hardware":{"gpus":[{"util":37}]}}"#);
        assert_eq!(summarize(&m2).gpu, "37%");
    }

    #[test]
    fn summarize_unknown_state_is_idle() {
        let m = metrics(r#"{"live":{"state":"weird"}}"#);
        assert_eq!(summarize(&m).state, State::Idle);
    }

    #[test]
    fn summarize_empty_payload_is_quiet_idle() {
        let s = summarize(&metrics("{}"));
        assert_eq!(s.state, State::Idle);
        assert_eq!(s.pp, 0.0);
        assert!(!s.pp_live && !s.tg_live);
        assert!(s.model.is_empty());
        assert!(s.gpu.is_empty());
        assert!(s.phase.is_empty());
    }

    #[test]
    fn summarize_model_prefers_engine() {
        let m = metrics(
            r#"{"engine":{"model":"engine-model"},"live":{"model":"live-model"}}"#,
        );
        assert_eq!(summarize(&m).model, "engine-model");
        let m2 = metrics(r#"{"live":{"model":"live-model"}}"#);
        assert_eq!(summarize(&m2).model, "live-model");
        let m3 = metrics("{}");
        assert_eq!(summarize(&m3).model, "");
    }

    #[test]
    fn summarize_live_rates_need_matching_state() {
        // Generating takes tok_s; a reading-only prefill is ignored.
        let m = metrics(
            r#"{"live":{"state":"generating","tok_s":12.5,"prefill_tok_s_mean":99.0}}"#,
        );
        let s = summarize(&m);
        assert!(s.tg_live);
        assert_eq!(s.tg, 12.5);
        assert!(!s.pp_live);
        // Reading takes prefill; a zero/negative live value is skipped.
        let m2 = metrics(r#"{"live":{"state":"reading","prefill_tok_s_mean":0.0,"tok_s":5.0}}"#);
        let s2 = summarize(&m2);
        assert!(!s2.pp_live);
        assert!(!s2.tg_live);
    }

    #[test]
    fn summarize_history_fallback_takes_any_real_read() {
        // 512 qualifying tokens over 256 ms -> 2000 tok/s.
        let ok = metrics(r#"{"requests":[{"prompt_tokens":512,"reused":0,"prompt_ms":256.0}]}"#);
        assert_eq!(summarize(&ok).pp, 2000.0);
        // A small but real read is still history: 40 tokens over 10 ms.
        let small =
            metrics(r#"{"requests":[{"prompt_tokens":511,"reused":471,"prompt_ms":10.0}]}"#);
        assert_eq!(summarize(&small).pp, 4000.0);
        // Fully cached (readn == 0) contributes no prefill rate: skipped.
        let cached =
            metrics(r#"{"requests":[{"prompt_tokens":800,"reused":800,"prompt_ms":12.0}]}"#);
        assert_eq!(summarize(&cached).pp, 0.0);
        // A cached newest request does not mask an older real read.
        let mixed = metrics(
            r#"{"requests":[{"prompt_tokens":800,"reused":800,"prompt_ms":12.0},
                {"prompt_tokens":900,"reused":0,"prompt_ms":100.0}]}"#,
        );
        assert_eq!(summarize(&mixed).pp, 9000.0);
    }

    #[test]
    fn fmt_rate_boundaries() {
        assert_eq!(fmt_rate(0.0, true), "0.0");
        assert_eq!(fmt_rate(9.9, true), "9.9");
        assert_eq!(fmt_rate(10.0, true), "10");
        assert_eq!(fmt_rate(999.0, true), "999");
        assert_eq!(fmt_rate(1000.0, true), "1.0k");
        assert_eq!(fmt_rate(9999.0, true), "10.0k");
        // "have" gates the em-dash: no value, no number.
        assert_eq!(fmt_rate(123.0, false), "—");
    }
}

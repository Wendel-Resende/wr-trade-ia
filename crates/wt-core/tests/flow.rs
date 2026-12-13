use wt_core::events::{EventBus, MarketEvent};
use wt_core::flow::{
    Aggressor::*, Engine, Fault, Outcome, Reading::*, Rules, Stream, Trade, Volume,
};
fn stream() -> Stream {
    Stream {
        symbol: "WIN".into(),
        session: "sim-1".into(),
        source: "sim".into(),
    }
}
fn engine() -> Engine {
    Engine::new(stream(), Rules::demo(5_000_000)).unwrap()
}
fn trade(i: u64) -> Trade {
    Trade {
        stream: stream(),
        seq: i,
        time_ms: i as i64 * 1000,
        received_ms: i as i64 * 1000,
        trade_id: i.to_string(),
        price_micros: 130_000_000_000,
        quantity: 1,
        aggressor: Buy,
        buy_agent: None,
        sell_agent: None,
        trade_type: None,
    }
}
#[test]
fn directions_exact_thresholds_and_unknown() {
    for (b, s, u, m, result) in [
        (6, 4, 0, 2, Up),
        (4, 6, 0, -2, Down),
        (6, 4, 0, 1, BuyStalled),
        (4, 6, 0, 0, SellStalled),
        (6, 4, 0, -2, BuyAgainstDrop),
        (4, 6, 0, 2, SellAgainstRise),
        (5, 5, 0, 5, Balanced),
        (9, 0, 1, 2, Up),
        (8, 0, 2, 2, LowCoverage),
        (0, 0, 10, 2, LowCoverage),
    ] {
        let mut e = engine();
        for i in 0..=10 {
            let mut p = trade(i);
            p.time_ms = i as i64 * 1500;
            p.received_ms = p.time_ms;
            p.aggressor = if i <= b {
                Buy
            } else if i <= b + s {
                Sell
            } else {
                Unknown
            };
            if i == 10 {
                p.price_micros += 5_000_000 * m
            }
            e.push(p).unwrap();
        }
        let f = e.snapshot(15_000).unwrap().unwrap();
        let w = &f.windows[0];
        assert_eq!(
            w.volume,
            Volume {
                buy: b,
                sell: s,
                unknown: u
            }
        );
        assert_eq!(w.reading, result);
        assert_eq!(
            w.delta,
            if u == 10 {
                None
            } else {
                Some(b as i64 - s as i64)
            }
        );
        assert_eq!(w.move_ticks, Some(m));
    }
}
#[test]
fn closed_right_windows_previous_and_session_after_eviction() {
    let mut e = engine();
    for i in 0..=1250 {
        let mut p = trade(i);
        p.quantity = i as u32 + 1;
        e.push(p).unwrap();
    }
    let f = e.snapshot(1_250_000).unwrap().unwrap();
    assert_eq!(f.cumulative_delta, Some((1..=1251).sum()));
    for w in &f.windows {
        let n = w.duration_ms / 1000;
        assert_eq!(w.delta, Some((1252 - n..=1251).sum()));
        assert_eq!(w.previous_delta, Some((1252 - 2 * n..=1251 - n).sum()));
        assert_eq!(
            w.by_price.values().map(|v| v.total()).sum::<u64>(),
            w.volume.total()
        );
    }
    assert_eq!(e.push(trade(0)), Ok(Outcome::Duplicate));
}
#[test]
fn identity_not_time_and_price() {
    let mut e = engine();
    let a = trade(1);
    let mut b = trade(2);
    b.time_ms = a.time_ms;
    e.push(a.clone()).unwrap();
    e.push(b).unwrap();
    let mut again = a.clone();
    again.received_ms = 9000;
    assert_eq!(e.push(again), Ok(Outcome::Duplicate));
    let s = e.snapshot(7000).unwrap().unwrap();
    assert_eq!(
        (s.accepted, s.duplicates, s.cumulative_delta),
        (2, 1, Some(2))
    );
    assert_eq!(s.windows[0].reading, Stale);
    let mut conflict = a;
    conflict.quantity = 23;
    assert_eq!(e.push(conflict), Err(Fault::Conflict));
    assert!(e.snapshot(8000).is_err());
}
#[test]
fn faults_are_sticky() {
    let mut cases = vec![(trade(3), Fault::Gap), (trade(0), Fault::Order)];
    for f in 0..7 {
        let mut t = trade(2);
        match f {
            0 => t.stream.symbol = "WDO".into(),
            1 => t.stream.source = "outra".into(),
            2 => t.stream.session = "outro".into(),
            3 => t.quantity = 0,
            4 => t.price_micros += 1,
            5 => t.trade_id.clear(),
            _ => t.received_ms = 1,
        }
        cases.push((t, if f < 3 { Fault::Stream } else { Fault::Invalid }));
    }
    for (t, f) in cases {
        let mut e = engine();
        e.push(trade(1)).unwrap();
        assert_eq!(e.push(t), Err(f));
        assert_eq!(e.push(trade(2)), Err(f));
        assert_eq!(e.snapshot(3000).unwrap_err(), f);
    }
}
#[test]
fn cold_stale_future_and_disconnect() {
    let mut e = engine();
    assert!(e.snapshot(0).unwrap().is_none());
    e.push(trade(1)).unwrap();
    assert_eq!(e.snapshot(999).unwrap_err(), Fault::Clock);
    assert_eq!(
        e.snapshot(1000).unwrap().unwrap().windows[0].reading,
        Warming
    );
    assert_eq!(e.snapshot(6001).unwrap().unwrap().windows[0].reading, Stale);
    e.disconnect();
    assert_eq!(e.snapshot(7000).unwrap_err(), Fault::Disconnected);
}
#[test]
fn silence_inside_window_blocks_even_after_new_print() {
    let mut e = engine();
    e.push(trade(0)).unwrap();
    let mut t = trade(1);
    t.time_ms = 15_000;
    t.received_ms = 15_000;
    e.push(t).unwrap();
    assert_eq!(
        e.snapshot(15000).unwrap().unwrap().windows[0].reading,
        Sparse
    );
}
#[test]
fn no_observable_aggressor_no_delta() {
    let mut e = engine();
    for i in 0..=30 {
        let mut t = trade(i);
        t.aggressor = Unknown;
        e.push(t).unwrap();
    }
    let f = e.snapshot(30_000).unwrap().unwrap();
    assert_eq!(f.cumulative_delta, None);
    assert_eq!(f.windows[0].previous_delta, None);
    assert_eq!(f.windows[0].reading, LowCoverage);
}
#[test]
fn bad_rules_rejected() {
    assert!(Engine::new(stream(), Rules::demo(0)).is_err());
    let mut r = Rules::demo(1);
    r.dominance_pct = 50;
    assert!(Engine::new(stream(), r).is_err());
}
#[tokio::test]
async fn actual_bus_carries_identified_trade() {
    let bus = EventBus::new(8);
    let mut rx = bus.subscribe();
    let mut e = engine();
    bus.publish(MarketEvent::Trade(trade(1)));
    let event = rx.recv().await.unwrap();
    if let MarketEvent::Trade(t) = event.as_ref() {
        e.push(t.clone()).unwrap();
    } else {
        panic!("evento errado")
    }
    assert_eq!(e.snapshot(1000).unwrap().unwrap().accepted, 1);
}

//! Release-only developer measurements, enabled with the startup-probe feature.
//! The grid script provisions an isolated local database and empty settings.
//! No instrumentation is compiled into the ordinary desktop application.

use super::DbUi;
use dbui_app::domain::{ConnectionConfig, Driver, TableRef, TlsMode};
use gpui::{App, Entity, FocusHandle, ScrollStrategy, Window};
use std::time::{Duration, Instant};

const PAGES: usize = 20;
const STEPS: usize = 220;

pub fn start(target: FocusHandle, root: Entity<DbUi>, window: &mut Window, cx: &mut App) {
    assert!(target.is_focused(window));
    eprintln!("AMBERBEAK_FRAME_READY");
    let driver = match std::env::var("AMBERBEAK_GRID_PROBE").as_deref() {
        Ok("pg") => Driver::Postgres,
        Ok("mysql") => Driver::MySql,
        _ => {
            let timer = cx.background_executor().timer(Duration::from_millis(30500));
            cx.spawn(async move |cx| {
                timer.await;
                cx.update(|cx| cx.quit()).ok();
            })
            .detach();
            return;
        }
    };
    let schema = if driver == Driver::Postgres {
        "public"
    } else {
        "dbui_test"
    };
    let mut config = ConnectionConfig::new(driver);
    config.host = "127.0.0.1".into();
    config.port = std::env::var("AMBERBEAK_GRID_PORT")
        .unwrap()
        .parse()
        .unwrap();
    config.database = "dbui_test".into();
    config.password = "dbui".into();
    config.tls = TlsMode::Disable;
    root.update(cx, |view, cx| {
        assert!(view.workspace.is_empty());
        let id = view.workspace.add(config);
        view.connect(id, cx);
    });
    Grid {
        root,
        table: TableRef::new(schema, "grid_probe"),
        began: Instant::now(),
        phase: Phase::Connecting,
        pages: vec![],
        frames: vec![],
    }
    .schedule(window);
}

enum Phase {
    Connecting,
    Fetch(Instant),
    Painted(Instant),
    Scroll(Instant),
}

struct Grid {
    root: Entity<DbUi>,
    table: TableRef,
    began: Instant,
    phase: Phase,
    pages: Vec<f64>,
    frames: Vec<f64>,
}

impl Grid {
    fn schedule(self, window: &mut Window) {
        window.on_next_frame(move |window, cx| self.step(window, cx));
        window.refresh();
    }

    fn step(mut self, window: &mut Window, cx: &mut App) {
        assert!(
            self.began.elapsed() < Duration::from_secs(60),
            "grid probe timed out"
        );
        match self.phase {
            Phase::Connecting => {
                if self.root.read(cx).workspace.active_driver().is_some() {
                    self.phase = Phase::Fetch(Instant::now());
                    self.root
                        .update(cx, |view, cx| view.open_table_tab(self.table.clone(), cx));
                }
            }
            Phase::Fetch(start) => {
                let view = self.root.read(cx);
                if view.loads_in_flight == 0 {
                    let result = view.tabs.active().unwrap().result().expect("first page");
                    assert_eq!((result.set.columns.len(), result.set.rows.len()), (20, 500));
                    // Wait one further display callback, so the frame with new
                    // rows has been drawn before recording the elapsed time.
                    self.phase = Phase::Painted(start);
                }
            }
            Phase::Painted(start) => {
                self.pages.push(start.elapsed().as_secs_f64() * 1000.);
                if self.pages.len() < PAGES {
                    self.phase = Phase::Fetch(Instant::now());
                    self.root.update(cx, |view, cx| view.load_active_table(cx));
                } else {
                    self.phase = Phase::Scroll(Instant::now());
                }
            }
            Phase::Scroll(previous) => {
                let now = Instant::now();
                self.frames
                    .push(now.duration_since(previous).as_secs_f64() * 1000.);
                if self.frames.len() > STEPS {
                    let scroll = self
                        .root
                        .read(cx)
                        .grid_scroll
                        .0
                        .borrow()
                        .base_handle
                        .offset();
                    assert!(f32::from(scroll.y) < -1000.0, "must really scroll");
                    stats("page_ms", &mut self.pages);
                    stats("frame_ms", &mut self.frames[1..]);
                    eprintln!("AMBERBEAK_GRID_DONE");
                    cx.quit();
                    return;
                }
                self.phase = Phase::Scroll(now);
                self.root.update(cx, |view, cx| {
                    view.grid_scroll
                        .scroll_to_item_strict(self.frames.len() * 2, ScrollStrategy::Top);
                    cx.notify();
                });
            }
        }
        self.schedule(window);
    }
}

fn stats(label: &str, values: &mut [f64]) {
    values.sort_unstable_by(f64::total_cmp);
    let n = values.len();
    let p95 = (n * 95).div_ceil(100) - 1;
    let median = (values[(n - 1) / 2] + values[n / 2]) / 2.;
    println!(
        "{label} n={n} median={median:.2} p95={:.2} max={:.2}",
        values[p95],
        values[n - 1]
    );
}

//! A tall view of the same completed two-second intervals as the compact strip.
use super::{LogView, Mark, dim, theme};
use ratatui::text::{Line, Span};

pub(super) fn scale(marks: &[Mark]) -> f64 {
    let peak = marks.iter().filter_map(|m| m.rate()).fold(1., f64::max);
    let step = 10f64.powf(peak.log10().floor());
    (peak / step).ceil() * step
}

#[cfg(test)]
mod tall {
    use super::*;

    fn tick(value: f64) -> String {
        if value >= 1e6 {
            format!("{value:.1e}")
        } else {
            value.to_string()
        }
    }

    pub(in crate::tui::monitor) fn history(
        v: &LogView<'_>,
        width: usize,
        height: usize,
        plain: bool,
    ) -> Vec<Line<'static>> {
        let ceiling = scale(&v.strip);
        let pos = |i: usize| 8 + i * (width - 20) / v.strip.len();
        let mut rows = Vec::with_capacity(height + 1);
        for y in (0..height).rev() {
            let axis = if y == height - 1 {
                tick(ceiling)
            } else if y == height / 2 - 1 {
                tick(ceiling / 2.)
            } else {
                String::new()
            };
            let mut line = Line::from(dim(format!("{axis:>6}  ")));
            for (i, mark) in v.strip.iter().enumerate() {
                let bar = match mark.rate() {
                    None => " ".into(),
                    Some(0.) if y == 0 => dim("·"),
                    Some(rate) => {
                        let units = (rate / ceiling * (height * 8) as f64).round() as usize;
                        let units = units
                            .max(usize::from(rate > 0.))
                            .saturating_sub(y * 8)
                            .min(8);
                        let color = if mark.errors > 0 {
                            theme::INCIDENT
                        } else {
                            theme::INFO
                        };
                        Span::styled([" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][units], color)
                    }
                };
                line.push_span(bar);
                let flag = plain && mark.errors > 0 && y == 0;
                line.push_span(if flag { "!" } else { " " });
                let gap = pos(i + 1) - pos(i) - 2;
                if gap > 0 {
                    line.push_span(" ".repeat(gap));
                }
            }
            rows.push(line);
        }
        let step = pos(14) - pos(0);
        let second = pos(28) - pos(14);
        rows.push(Line::from(dim(format!(
            "        {:<step$}{:<second$}Now",
            "−60s", "−30s"
        ))));
        rows
    }

    #[test]
    fn chart_uses_pair_means_and_keeps_failures_visible_in_plain_text() {
        let s = crate::monitor::log::tests::minute(1);
        let v = LogView::new(&s);
        let rows = history(&v, 80, 6, false);
        assert_eq!(rows.len(), 7);
        assert!(rows[0].to_string().starts_with("   200  "));
        assert!(rows[3].to_string().starts_with("   100  "));
        // The last pair averages 178/s, or 43 of 48 eighths at a scale of 200.
        assert_eq!(rows[0].to_string().chars().nth(66), Some('▃'));
        assert_eq!(
            rows[6].to_string(),
            "        −60s                        −30s                        Now"
        );
        assert_eq!(
            history(&v, 80, 6, true)[5]
                .to_string()
                .trim_end()
                .chars()
                .rev()
                .take(6)
                .collect::<String>(),
            "!█!█!█"
        );
        for w in [80, 81, 100, 120] {
            assert!(history(&v, w, 6, false).iter().all(|l| l.width() <= w));
        }
    }

    #[test]
    fn chart_distinguishes_unseen_time_idle_and_tiny_nonzero_rates() {
        let mut s = crate::monitor::log::tests::minute(60);
        s.history = vec![1, 0, 0, u64::MAX, 0];
        s.severity_history = vec![Default::default(); 5];
        let rows = history(&LogView::new(&s), 80, 6, true);
        assert_eq!(
            rows[5].to_string().trim_end(),
            format!("{}▁ · █", " ".repeat(62))
        );
        assert!(rows[0].width() <= 80);
    }
}

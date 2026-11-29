//! A live query as one series of a chart.

use crate::live::{Diff, LiveQuery, Subscription};
use crate::model::{FieldId, Record};
use crate::StoreError;
use renderfi::{NodeId, Ui};
use rf_charts::Series;

/// Shows a live query as series `series` of a `chart` node: one point per
/// row, x and y from two number fields (no x field: the row number).
/// Sort the query by the x field: a chart keeps its points in x order.
///
/// What a sync costs: a changed y (same x, same place) is O(log n) per
/// point; rows added at the end are appended (O(1) each, live data);
/// anything else rebuilds the series from the query (O(n)).
pub struct ChartView {
    sub: Subscription,
    node: NodeId,
    series: usize,
    x: Option<FieldId>,
    y: FieldId,
}

impl ChartView {
    /// Show `live` as series `series` of `chart` (made if the chart has
    /// fewer series), named `name`.
    pub fn new(ui: &mut Ui, chart: NodeId, series: usize, name: &str, live: &LiveQuery, x: Option<&str>, y: &str) -> Result<ChartView, StoreError> {
        let collection = live.collection();
        let field = |n: &str| live.field(n).ok_or_else(|| StoreError::UnknownField(collection.clone(), n.into()));
        let x = x.map(field).transpose()?;
        let y = field(y)?;
        let v = ChartView { sub: live.subscribe(), node: chart, series, x, y };
        let points = v.points();
        let ok = rf_charts::edit(ui, chart, |data| {
            while data.series.len() <= series {
                data.series.push(Series::new(format!("Series {}", data.series.len() + 1), []));
            }
            data.series[series].name = name.to_string();
            data.series[series].set_points(points);
        });
        if !ok {
            return Err(StoreError::Invalid("ChartView: the node is not a chart".into()));
        }
        Ok(v)
    }

    fn point(&self, i: usize, r: &Record) -> (f64, f64) {
        (self.x.map_or(i as f64, |x| r.number(x)), r.number(self.y))
    }

    fn points(&self) -> Vec<(f64, f64)> {
        self.sub.query().read().iter().enumerate().map(|(i, r)| self.point(i, r)).collect()
    }

    /// Apply the query's changes to the series. Returns true if it changed.
    pub fn sync(&mut self, ui: &mut Ui) -> bool {
        let diffs = self.sub.take();
        if diffs.is_empty() {
            return false;
        }
        let s = self.series;
        let Some(len) = rf_charts::with(ui, self.node, |c, _| c.data().series.get(s).map_or(0, Series::len)) else { return false };
        // the cheap cases: new y values in place, or points at the end
        let mut ys = Vec::new();
        let mut tail = Vec::new();
        let mut n = len;
        let mut simple = true;
        for d in &diffs {
            match d {
                Diff::Update { index, before, after } if self.x.is_none_or(|x| before.get(x) == after.get(x)) && *index < n && tail.is_empty() => {
                    ys.push((*index, after.number(self.y)));
                }
                Diff::Insert { index, record } if *index == n => {
                    tail.push(self.point(n, record));
                    n += 1;
                }
                _ => {
                    simple = false;
                    break;
                }
            }
        }
        // appended points must come after the last one in x
        if simple && !tail.is_empty() {
            let last = rf_charts::with(ui, self.node, |c, _| c.data().series[s].x().last().copied()).flatten();
            simple = tail.is_sorted_by(|a, b| a.0 <= b.0) && last.is_none_or(|l| tail[0].0 >= l);
        }
        if !simple {
            let points = self.points();
            return rf_charts::edit(ui, self.node, |data| data.series[s].set_points(points));
        }
        if !ys.is_empty() {
            rf_charts::edit(ui, self.node, |data| {
                for (i, y) in ys {
                    data.series[s].set_y(i, y);
                }
            });
        }
        if !tail.is_empty() {
            rf_charts::append(ui, self.node, s, &tail);
        }
        true
    }
}

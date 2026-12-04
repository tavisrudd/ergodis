//! The example's cold solve-record presentation, after its operation clock.

#[derive(Clone, serde::Serialize)]
pub struct SolveRecord<'a> {
    pub row: &'a str,
    pub side: &'a str,
    pub status: &'a str,
    pub detail: &'a str,
    pub repetitions: u32,
    pub elapsed_ns: String,
    pub answer: i64,
    pub work: u64,
    pub representation: u64,
    pub certificate_bytes: u64,
    pub replay_ns: String,
    pub peak_rss_kib: u64,
    pub dominance: &'a serde_json::Value,
}

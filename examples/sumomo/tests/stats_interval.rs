// sumomo の --stats-interval が指定した間隔で統計情報を出力することを child process 経由で検証する。
//
// 実 Sora へ接続し、stderr に出力される `sumomo stats:` を JSON として解析する。
// Sora への接続情報は e2e-tests/.env または CI の環境変数から読む。

mod helpers {
    pub mod process;
    pub mod sora;
}

use std::time::Duration;

use helpers::process::run_sumomo;
use helpers::sora::{build_cli_args, generate_channel_id, load_env, signaling_urls};
use nojson::{RawJson, RawJsonValue};

/// sumomo の child process の終了を待つ時間。
const SUMOMO_TIMEOUT: Duration = Duration::from_secs(30);

/// 統計出力を観測する接続時間 (秒)。
const STATS_DURATION_SECONDS: u64 = 8;

/// `--stats-interval` に指定する間隔 (秒)。
const STATS_INTERVAL_SECONDS: u64 = 1;

/// 統計ログの出力間隔として許容する下限 (ミリ秒)。
const MIN_STATS_INTERVAL_MS: u64 = 800;

/// 統計ログの出力間隔として許容する上限 (ミリ秒)。
const MAX_STATS_INTERVAL_MS: u64 = 1200;

/// 統計ログの最小件数。
///
/// `STATS_DURATION_SECONDS` の間に初回 tick と 1 秒ごとの tick で
/// `STATS_DURATION_SECONDS` 件が出力される。起動・終了処理の遅れで 1 件欠けても
/// 検出できるよう、1 件少ない値を下限にする。
const MIN_STATS_LOG_COUNT: usize = STATS_DURATION_SECONDS as usize - 1;

/// `sumomo stats:` 行から抽出した統計ログ。
struct StatsLog {
    /// ログの経過時間 (ミリ秒)。
    timestamp_ms: u64,
    /// JSON 配列に含まれる統計エントリの type。
    stat_types: Vec<String>,
}

/// stderr の `sumomo stats:` 行を JSON として解析する。
fn parse_stats_logs(stderr: &str) -> Vec<StatsLog> {
    stderr
        .lines()
        .filter(|line| line.contains("sumomo stats: "))
        .map(|line| {
            let (_, payload) = line
                .split_once("sumomo stats: ")
                .expect("統計ログに `sumomo stats: ` が含まれていません");
            parse_stats_log(line, payload)
        })
        .collect()
}

/// 統計ログ 1 行を解析する。
///
/// JSON 配列の各要素に type / id / timestamp が存在することを検証し、
/// 要素の type を返す。
fn parse_stats_log(line: &str, payload: &str) -> StatsLog {
    let timestamp_ms = parse_log_timestamp(line).expect("統計ログのタイムスタンプを取得できません");
    let json = RawJson::parse(payload).expect("統計ログが JSON としてパースできません");
    let stats = json
        .value()
        .to_array()
        .expect("統計ログが JSON 配列ではありません");
    StatsLog {
        timestamp_ms,
        stat_types: stats.map(parse_stat_type).collect(),
    }
}

/// 統計エントリから type を取り出し、id と timestamp が存在することを検証する。
fn parse_stat_type(stat: RawJsonValue<'_, '_>) -> String {
    let stat_type: String = stat
        .to_member("type")
        .expect("統計エントリの type を取得できません")
        .required()
        .expect("統計エントリに type がありません")
        .try_into()
        .expect("統計エントリの type が文字列ではありません");
    let id: String = stat
        .to_member("id")
        .expect("統計エントリの id を取得できません")
        .required()
        .expect("統計エントリに id がありません")
        .try_into()
        .expect("統計エントリの id が文字列ではありません");
    let timestamp: u64 = stat
        .to_member("timestamp")
        .expect("統計エントリの timestamp を取得できません")
        .required()
        .expect("統計エントリに timestamp がありません")
        .try_into()
        .expect("統計エントリの timestamp が整数ではありません");
    assert!(!stat_type.is_empty(), "統計エントリの type が空です");
    assert!(!id.is_empty(), "統計エントリの id が空です");
    assert!(timestamp > 0, "統計エントリの timestamp が 0 です");
    stat_type
}

/// ログ行先頭の `[秒:ミリ秒]` をミリ秒に変換する。
fn parse_log_timestamp(line: &str) -> Option<u64> {
    let rest = line.strip_prefix('[')?;
    let (seconds, rest) = rest.split_once(':')?;
    let (millis, _) = rest.split_once(']')?;
    let seconds: u64 = seconds.parse().ok()?;
    let millis: u64 = millis.parse().ok()?;
    Some(seconds * 1000 + millis)
}

/// `--stats-interval` で指定した周期ごとに統計ログが出力されることを確認する。
#[test]
fn stats_interval_outputs_at_requested_interval() {
    load_env();
    let urls = signaling_urls();
    let channel_id = generate_channel_id();
    let duration = STATS_DURATION_SECONDS.to_string();
    let stats_interval = STATS_INTERVAL_SECONDS.to_string();
    let args = build_cli_args(
        &urls,
        &channel_id,
        &["--duration", &duration, "--stats-interval", &stats_interval],
    );
    let output = run_sumomo(&args, &[], SUMOMO_TIMEOUT);
    assert!(
        output.status.success(),
        "stats-interval を指定した sumomo が exit 0 になる必要があります:\n{}",
        output.message(&urls)
    );

    let logs = parse_stats_logs(&output.stderr);
    assert!(
        logs.len() >= MIN_STATS_LOG_COUNT,
        "統計ログが {} 件以上出力される必要があります: count={}",
        MIN_STATS_LOG_COUNT,
        logs.len()
    );
    for log in &logs {
        assert!(
            !log.stat_types.is_empty(),
            "統計ログの JSON 配列が空です: timestamp={}ms",
            log.timestamp_ms
        );
        assert!(
            log.stat_types
                .iter()
                .any(|stat_type| stat_type == "peer-connection"),
            "統計ログに peer-connection の統計が含まれていません: types={:?}",
            log.stat_types
        );
    }
    // 接続が確立した後は transport の統計も含まれる。
    assert!(
        logs.iter().any(|log| log
            .stat_types
            .iter()
            .any(|stat_type| stat_type == "transport")),
        "統計ログに transport の統計が含まれていません"
    );

    // 最初の区間は統計タスクの起動から接続確立までの待ち時間を含むため、
    // 2 件目以降の区間で --stats-interval の周期を検証する。
    for pair in logs[1..].windows(2) {
        let interval = pair[1].timestamp_ms - pair[0].timestamp_ms;
        assert!(
            (MIN_STATS_INTERVAL_MS..=MAX_STATS_INTERVAL_MS).contains(&interval),
            "統計ログの出力間隔が {} 秒付近ではありません: interval={}ms timestamps={:?}",
            STATS_INTERVAL_SECONDS,
            interval,
            logs.iter().map(|log| log.timestamp_ms).collect::<Vec<_>>()
        );
    }
}

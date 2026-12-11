//! Data lake Parquet: candles em `bars/<symbol>/<period>/date=YYYY-MM-DD/part.parquet`.
//! Preços em micros (i64) — determinístico, sem float gravado.

use std::path::PathBuf;

use arrow::array::{Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use parquet::arrow::arrow_writer::ArrowWriter;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;

use crate::model::{BookLevel, Candle, Tick};

pub struct ParquetStore {
    root: PathBuf,
}

fn schema() -> Schema {
    Schema::new(vec![
        Field::new("time", DataType::Utf8, false),
        Field::new("open_micros", DataType::Int64, false),
        Field::new("high_micros", DataType::Int64, false),
        Field::new("low_micros", DataType::Int64, false),
        Field::new("close_micros", DataType::Int64, false),
        Field::new("tick_volume", DataType::Int64, false),
        Field::new("volume", DataType::Int64, false),
        Field::new("spread", DataType::Int64, true),
        // proveniência mínima (princípio não negociável nº 2 do vault)
        Field::new("source", DataType::Utf8, false),
    ])
}

impl ParquetStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Grava candles de um símbolo/período. Retorna o caminho do arquivo.
    /// O particionamento por dia usa o prefixo "date=" da barra mais antiga.
    pub fn write_candles(
        &self,
        symbol: &str,
        period: &str,
        source: &str,
        candles: &[Candle],
    ) -> Result<PathBuf, String> {
        if candles.is_empty() {
            return Err("nenhum candle para gravar".into());
        }
        let day: String = candles[0].time.chars().take(10).collect();
        let dir = self
            .root
            .join("bars")
            .join(symbol)
            .join(period)
            .join(format!("date={day}"));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join(format!("part-{}.parquet", chrono::Utc::now().format("%Y%m%dT%H%M%SZ")));

        let n = candles.len();
        let batch = RecordBatch::try_new(
            Arc::new(schema()),
            vec![
                Arc::new(StringArray::from(
                    candles.iter().map(|c| c.time.as_str()).collect::<Vec<_>>(),
                )),
                Arc::new(Int64Array::from(candles.iter().map(|c| c.open_micros).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(candles.iter().map(|c| c.high_micros).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(candles.iter().map(|c| c.low_micros).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(candles.iter().map(|c| c.close_micros).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(candles.iter().map(|c| c.tick_volume).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(candles.iter().map(|c| c.volume).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(
                    candles.iter().map(|c| c.spread).collect::<Vec<Option<i64>>>(),
                )),
                Arc::new(StringArray::from(vec![source; n])),
            ],
        )
        .map_err(|e| e.to_string())?;

        write_batch(&file, &batch)
    }

    /// Grava ticks em `ticks/<symbol>/date=YYYY-MM-DD/part-*.parquet`.
    pub fn write_ticks(
        &self,
        symbol: &str,
        source: &str,
        ticks: &[Tick],
    ) -> Result<PathBuf, String> {
        if ticks.is_empty() {
            return Err("nenhum tick para gravar".into());
        }
        let day = day_of_ms(ticks[0].time_ms);
        let dir = self.root.join("ticks").join(symbol).join(format!("date={day}"));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join(format!("part-{}.parquet", chrono::Utc::now().format("%Y%m%dT%H%M%SZ")));
        let n = ticks.len();
        let batch = RecordBatch::try_new(
            Arc::new(ticks_schema()),
            vec![
                Arc::new(Int64Array::from(ticks.iter().map(|t| t.time_ms).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(
                    ticks.iter().map(|t| t.bid_micros.unwrap_or(0)).collect::<Vec<_>>(),
                )),
                Arc::new(Int64Array::from(
                    ticks.iter().map(|t| t.ask_micros.unwrap_or(0)).collect::<Vec<_>>(),
                )),
                Arc::new(Int64Array::from(
                    ticks.iter().map(|t| t.last_micros.unwrap_or(0)).collect::<Vec<_>>(),
                )),
                Arc::new(Int64Array::from(
                    ticks.iter().map(|t| t.volume.unwrap_or(0)).collect::<Vec<_>>(),
                )),
                Arc::new(StringArray::from(vec![source; n])),
            ],
        )
        .map_err(|e| e.to_string())?;
        write_batch(&file, &batch)
    }

    /// Lê os `limit` candles mais recentes de um símbolo/período do lake
    /// (datas mais novas primeiro; retorno cronológico ascendente).
    pub fn read_candles(&self, symbol: &str, period: &str, limit: usize) -> Result<Vec<Candle>, String> {
        let root = self.root.join("bars").join(symbol).join(period);
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
            .map_err(|e| format!("sem barras para {symbol} {period}: {e}"))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs.reverse();
        let mut out: Vec<Candle> = Vec::new();
        'days: for dir in dirs {
            if out.len() >= limit {
                break;
            }
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map_err(|e| e.to_string())?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().map_or(false, |x| x == "parquet"))
                .collect();
            files.sort();
            for f in files {
                let file = std::fs::File::open(&f).map_err(|e| e.to_string())?;
                let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
                    .map_err(|e| e.to_string())?
                    .build()
                    .map_err(|e| e.to_string())?;
                for batch in reader {
                    let batch = batch.map_err(|e| e.to_string())?;
                    let i64col = |i: usize| {
                        batch.column(i).as_any().downcast_ref::<Int64Array>().cloned()
                    };
                    let strcol = |i: usize| {
                        batch.column(i).as_any().downcast_ref::<StringArray>().cloned()
                    };
                    let (time, o, h, l, c, tv, v) = (
                        strcol(0), i64col(1), i64col(2), i64col(3), i64col(4), i64col(5), i64col(6),
                    );
                    let spread = i64col(7);
                    for r in 0..batch.num_rows() {
                        out.push(Candle {
                            time: time.as_ref().map(|a| a.value(r).to_string()).unwrap_or_default(),
                            open_micros: o.as_ref().map(|a| a.value(r)).unwrap_or(0),
                            high_micros: h.as_ref().map(|a| a.value(r)).unwrap_or(0),
                            low_micros: l.as_ref().map(|a| a.value(r)).unwrap_or(0),
                            close_micros: c.as_ref().map(|a| a.value(r)).unwrap_or(0),
                            tick_volume: tv.as_ref().map(|a| a.value(r)).unwrap_or(0),
                            volume: v.as_ref().map(|a| a.value(r)).unwrap_or(0),
                            spread: if batch.column(7).is_null(r) { None } else { spread.as_ref().map(|a| a.value(r)) },
                        });
                    }
                }
                if out.len() >= limit {
                    break 'days;
                }
            }
        }
        out.sort_by(|a, b| a.time.cmp(&b.time));
        if out.len() > limit {
            out = out.split_off(out.len() - limit);
        }
        Ok(out)
    }

    /// Lê os `limit` ticks mais recentes de um símbolo (datas mais novas
    /// primeiro no disco; retorno em ordem cronológica ascendente).
    pub fn read_ticks(&self, symbol: &str, limit: usize) -> Result<Vec<Tick>, String> {
        let root = self.root.join("ticks").join(symbol);
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
            .map_err(|e| format!("sem fita para {symbol}: {e}"))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs.reverse(); // data mais recente primeiro
        let mut out: Vec<Tick> = Vec::new();
        'days: for dir in dirs {
            if out.len() >= limit {
                break;
            }
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map_err(|e| e.to_string())?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().map_or(false, |x| x == "parquet"))
                .collect();
            files.sort();
            files.reverse();
            for f in files {
                let file = std::fs::File::open(&f).map_err(|e| e.to_string())?;
                let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
                    .map_err(|e| e.to_string())?
                    .build()
                    .map_err(|e| e.to_string())?;
                for batch in reader {
                    let batch = batch.map_err(|e| e.to_string())?;
                    let col = |i: usize| {
                        batch
                            .column(i)
                            .as_any()
                            .downcast_ref::<Int64Array>()
                            .cloned()
                            .unwrap_or_else(|| Int64Array::from(Vec::<i64>::new()))
                    };
                    let (time, bid, ask, last, vol) = (col(0), col(1), col(2), col(3), col(4));
                    for r in 0..batch.num_rows() {
                        out.push(Tick {
                            time_ms: time.value(r),
                            bid_micros: Some(bid.value(r)),
                            ask_micros: Some(ask.value(r)),
                            last_micros: Some(last.value(r)),
                            volume: Some(vol.value(r)),
                        });
                    }
                }
                if out.len() >= limit {
                    break 'days;
                }
            }
        }
        out.sort_by_key(|t| t.time_ms);
        if out.len() > limit {
            out = out.split_off(out.len() - limit);
        }
        Ok(out)
    }

    /// Grava snapshot do livro em `book/<symbol>/date=YYYY-MM-DD/part-*.parquet`.
    /// Uma linha por nível, com o instante do snapshot em UTC (ms).
    pub fn write_book(
        &self,
        symbol: &str,
        snapshot_ms: i64,
        source: &str,
        levels: &[BookLevel],
    ) -> Result<PathBuf, String> {
        if levels.is_empty() {
            return Err("nenhum nível de book para gravar".into());
        }
        let day = day_of_ms(snapshot_ms);
        let dir = self.root.join("book").join(symbol).join(format!("date={day}"));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // nome único por snapshot: evita sobrescrever arquivos do mesmo flush
        let file = dir.join(format!("part-{}-snap{}.parquet", chrono::Utc::now().format("%Y%m%dT%H%M%SZ"), snapshot_ms));
        let n = levels.len();
        let batch = RecordBatch::try_new(
            Arc::new(book_schema()),
            vec![
                Arc::new(Int64Array::from(vec![snapshot_ms; n])),
                Arc::new(StringArray::from(
                    levels
                        .iter()
                        .map(|l| match l.side {
                            crate::model::BookSide::Bid => "bid",
                            crate::model::BookSide::Ask => "ask",
                        })
                        .collect::<Vec<_>>(),
                )),
                Arc::new(Int64Array::from(
                    levels.iter().map(|l| l.price_micros).collect::<Vec<_>>(),
                )),
                Arc::new(Int64Array::from(
                    levels.iter().map(|l| l.quantity).collect::<Vec<_>>(),
                )),
                Arc::new(StringArray::from(vec![source; n])),
            ],
        )
        .map_err(|e| e.to_string())?;
        write_batch(&file, &batch)
    }
}

fn ticks_schema() -> Schema {
    Schema::new(vec![
        Field::new("time_ms", DataType::Int64, false),
        Field::new("bid_micros", DataType::Int64, false),
        Field::new("ask_micros", DataType::Int64, false),
        Field::new("last_micros", DataType::Int64, false),
        Field::new("volume", DataType::Int64, false),
        Field::new("source", DataType::Utf8, false),
    ])
}

fn book_schema() -> Schema {
    Schema::new(vec![
        Field::new("snapshot_ms", DataType::Int64, false),
        Field::new("side", DataType::Utf8, false),
        Field::new("price_micros", DataType::Int64, false),
        Field::new("quantity", DataType::Int64, false),
        Field::new("source", DataType::Utf8, false),
    ])
}

fn day_of_ms(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".into())
}

fn write_batch(file: &std::path::Path, batch: &RecordBatch) -> Result<PathBuf, String> {
    let f = std::fs::File::create(file).map_err(|e| e.to_string())?;
    let props = WriterProperties::builder()
        .set_compression(Compression::SNAPPY)
        .build();
    let mut writer = ArrowWriter::try_new(f, batch.schema(), Some(props))
        .map_err(|e| e.to_string())?;
    writer.write(batch).map_err(|e| e.to_string())?;
    writer.close().map_err(|e| e.to_string())?;
    Ok(file.to_path_buf())
}

use std::sync::Arc;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escreve_e_le_candles() {
        let dir = std::env::temp_dir().join(format!("wt-test-{}", std::process::id()));
        let store = ParquetStore::new(&dir);
        let candles = vec![Candle {
            time: "2026-12-09T13:00:00Z".into(),
            open_micros: 5_699_500_000,
            high_micros: 5_701_500_000,
            low_micros: 5_696_500_000,
            close_micros: 5_698_500_000,
            tick_volume: 5386,
            volume: 28216,
            spread: Some(500),
        }];
        let path = store.write_candles("WDOF27", "M5", "mt5-mcp", &candles).unwrap();
        assert!(path.exists());

        // relê com o parquet crate
        use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
        let f = std::fs::File::open(&path).unwrap();
        let reader = ParquetRecordBatchReaderBuilder::try_new(f).unwrap().build().unwrap();
        let batches: Vec<_> = reader.collect::<Result<Vec<_>, _>>().unwrap();
        let rows: usize = batches.iter().map(|b| b.num_rows()).sum();
        assert_eq!(rows, 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn vazio_e_erro() {
        let dir = std::env::temp_dir().join(format!("wt-test-empty-{}", std::process::id()));
        let store = ParquetStore::new(&dir);
        assert!(store.write_candles("X", "M5", "s", &[]).is_err());
    }

    #[test]
    fn read_candles_le_o_que_escreveu() {
        let dir = std::env::temp_dir().join(format!("wt-test-bars-{}", std::process::id()));
        let store = ParquetStore::new(&dir);
        let candles = vec![
            Candle { time: "2026-12-09T13:00:00Z".into(), open_micros: 100, high_micros: 110, low_micros: 90, close_micros: 105, tick_volume: 1, volume: 2, spread: Some(5) },
            Candle { time: "2026-12-09T13:05:00Z".into(), open_micros: 105, high_micros: 115, low_micros: 100, close_micros: 110, tick_volume: 3, volume: 4, spread: None },
        ];
        store.write_candles("WDOF27", "M5", "mt5-mcp", &candles).unwrap();
        let got = store.read_candles("WDOF27", "M5", 10).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].open_micros, 100);
        assert_eq!(got[1].spread, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn read_ticks_le_o_que_escreveu() {
        let dir = std::env::temp_dir().join(format!("wt-test-ticks-{}", std::process::id()));
        let store = ParquetStore::new(&dir);
        let ticks = vec![
            Tick { time_ms: 1_000, bid_micros: Some(100), ask_micros: Some(101), last_micros: Some(100), volume: Some(0) },
            Tick { time_ms: 2_000, bid_micros: Some(100), ask_micros: Some(102), last_micros: Some(102), volume: Some(0) },
            Tick { time_ms: 3_000, bid_micros: Some(101), ask_micros: Some(102), last_micros: Some(101), volume: Some(0) },
        ];
        store.write_ticks("WDOF27", "mt5-mcp", &ticks).unwrap();
        let got = store.read_ticks("WDOF27", 10).unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].time_ms, 1_000);
        assert_eq!(got[2].last_micros, Some(101));
        // limite respeita os mais recentes
        assert_eq!(store.read_ticks("WDOF27", 2).unwrap()[1].time_ms, 3_000);
        std::fs::remove_dir_all(&dir).ok();
    }
}
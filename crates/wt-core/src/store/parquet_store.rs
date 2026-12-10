//! Data lake Parquet: candles em `bars/<symbol>/<period>/date=YYYY-MM-DD/part.parquet`.
//! Preços em micros (i64) — determinístico, sem float gravado.

use std::path::PathBuf;

use arrow::array::{Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use parquet::arrow::arrow_writer::ArrowWriter;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;

use crate::model::Candle;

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

        let f = std::fs::File::create(&file).map_err(|e| e.to_string())?;
        let props = WriterProperties::builder()
            .set_compression(Compression::SNAPPY)
            .build();
        let mut writer = ArrowWriter::try_new(f, batch.schema(), Some(props))
            .map_err(|e| e.to_string())?;
        writer.write(&batch).map_err(|e| e.to_string())?;
        writer.close().map_err(|e| e.to_string())?;
        Ok(file)
    }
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
}
use serde_json::Value;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::Path,
};

const STRIDE: usize = 64;
#[derive(Clone, Copy, Default)]
struct Cursor {
    offset: u64,
    index: usize,
    previous: Option<u64>,
    elapsed: u64,
}

pub struct Frame {
    pub ms: u64,
    pub row: Value,
}

pub struct Recording {
    file: BufReader<File>,
    anchors: Vec<Cursor>,
    cursor: Cursor,
    pub header: Value,
    pub count: usize,
    pub duration: u64,
    pub damaged: usize,
    pub rollbacks: usize,
    pub gaps: usize,
    pub dropped: Option<u64>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

impl Recording {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = BufReader::new(File::open(path)?);
        let mut buf = Vec::new();
        file.read_until(b'\n', &mut buf)?;
        let header: Value = serde_json::from_slice(&buf)?;
        if header["kind"] != "header" || !header["domains"].is_array() {
            return Err(invalid("Expected JSONL header"));
        }
        if header["schema"].as_u64() != Some(crate::record::SCHEMA) {
            return Err(invalid(&format!(
                "Unsupported recording schema {}. Only JSONL v{} is supported.",
                header["schema"],
                crate::record::SCHEMA
            )));
        }
        let interval = header["interval_ms"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or_else(|| invalid("Invalid interval_ms"))?;
        let mut rec = Self {
            file,
            header,
            anchors: vec![],
            cursor: Cursor {
                offset: buf.len() as u64,
                ..Default::default()
            },
            count: 0,
            duration: 0,
            damaged: 0,
            rollbacks: 0,
            gaps: 0,
            dropped: None,
        };
        while let Some(row) = rec.read(&mut buf, true)? {
            if rec.count.is_multiple_of(STRIDE) {
                rec.anchors.push(rec.cursor);
            }
            let t = row["t"].as_u64().unwrap();
            if let Some(prev) = rec.cursor.previous {
                rec.rollbacks += usize::from(t < prev);
                rec.gaps += usize::from(t.saturating_sub(prev) > interval.saturating_mul(2));
            }
            rec.advance(t, buf.len());
            rec.count += 1;
        }
        if rec.count == 0 {
            return Err(invalid("No readable samples"));
        }
        rec.duration = rec.cursor.elapsed;
        Ok(rec)
    }

    // Anchors retain the previous wall time so seeks reproduce clock rollbacks.
    fn read(&mut self, buf: &mut Vec<u8>, indexing: bool) -> io::Result<Option<Value>> {
        loop {
            buf.clear();
            let size = self.file.read_until(b'\n', buf)?;
            if size == 0 {
                return Ok(None);
            }
            let row = serde_json::from_slice::<Value>(buf).unwrap_or(Value::Null);
            if row["kind"] == "sample" && row["t"].is_u64() && row["seq"].is_u64() {
                if indexing && self.dropped.take().is_some() {
                    self.damaged += 1
                }
                return Ok(Some(row));
            }
            if indexing {
                if row["kind"] == "footer"
                    && row["samples"].as_u64() == Some(self.count as u64)
                    && row["dropped"].is_u64()
                {
                    self.dropped = row["dropped"].as_u64();
                } else {
                    self.damaged += 1;
                }
            }
            self.cursor.offset += size as u64;
        }
    }

    fn advance(&mut self, t: u64, size: usize) {
        let c = &mut self.cursor;
        c.elapsed = c
            .elapsed
            .saturating_add(t.saturating_sub(c.previous.unwrap_or(t)));
        c.previous = Some(t);
        c.index += 1;
        c.offset += size as u64;
    }

    pub fn at(&mut self, index: usize) -> io::Result<Frame> {
        if index >= self.count {
            return Err(invalid("Sample out of range"));
        }
        if self.cursor.index > index || index - self.cursor.index >= STRIDE {
            self.cursor = self.anchors[index / STRIDE];
            self.file.seek(SeekFrom::Start(self.cursor.offset))?;
        }
        let mut buf = Vec::new();
        loop {
            let row = self
                .read(&mut buf, false)?
                .ok_or_else(|| invalid("Recording changed"))?;
            self.advance(row["t"].as_u64().unwrap(), buf.len());
            if self.cursor.index > index {
                return Ok(Frame {
                    ms: self.cursor.elapsed,
                    row,
                });
            }
        }
    }

    pub fn lower_bound(&mut self, ms: u64) -> io::Result<usize> {
        let block = self
            .anchors
            .partition_point(|c| c.elapsed < ms)
            .saturating_sub(1);
        for i in block * STRIDE..self.count {
            if self.at(i)?.ms >= ms {
                return Ok(i);
            }
        }
        Ok(self.count)
    }
}

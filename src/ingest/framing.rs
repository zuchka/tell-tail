//! Allocation-bounded physical line framer.
//! Salvaged from Tell-Tail v0.7 (MIT).

/// Frames physical lines without retaining more than `limit` bytes of a record.
/// Oversized lines produce exactly one `(&[], true)` event at their terminator.
pub struct Framer {
    partial: Vec<u8>,
    pending: u64,
    limit: usize,
    oversized: bool,
}

impl Framer {
    pub fn new(limit: usize) -> Self {
        assert!(limit > 0);
        Self {
            partial: Vec::new(),
            pending: 0,
            limit,
            oversized: false,
        }
    }

    pub fn pending_bytes(&self) -> u64 {
        self.pending
    }

    pub fn feed(&mut self, input: &[u8], mut emit: impl FnMut(&[u8], bool)) {
        self.feed_counted(input, |line, oversized, _| emit(line, oversized));
    }

    pub fn feed_counted(&mut self, mut input: &[u8], mut emit: impl FnMut(&[u8], bool, u64)) {
        while !input.is_empty() {
            let end = memchr::memchr(b'\n', input);
            let size = end.unwrap_or(input.len());
            let segment = &input[..size];
            self.pending = self.pending.saturating_add(size as u64);
            self.oversized |= self.pending > self.limit as u64;
            if end.is_some() {
                let consumed = self.pending.saturating_add(1);
                if self.oversized {
                    emit(&[], true, consumed);
                } else if self.partial.is_empty() {
                    emit(strip_cr(segment), false, consumed);
                } else {
                    self.partial.extend_from_slice(segment);
                    emit(strip_cr(&self.partial), false, consumed);
                }
                self.clear();
                input = &input[size + 1..];
            } else {
                if !self.oversized {
                    self.partial.extend_from_slice(segment);
                }
                break;
            }
        }
    }

    pub fn finish(&mut self, mut emit: impl FnMut(&[u8], bool)) {
        self.finish_counted(|line, oversized, _| emit(line, oversized));
    }

    pub fn finish_counted(&mut self, mut emit: impl FnMut(&[u8], bool, u64)) {
        if self.pending != 0 {
            emit(
                if self.oversized {
                    &[]
                } else {
                    strip_cr(&self.partial)
                },
                self.oversized,
                self.pending,
            );
            self.clear();
        }
    }

    pub fn clear(&mut self) {
        self.partial.clear();
        self.pending = 0;
        self.oversized = false;
    }
}

fn strip_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_boundaries_and_oversized_records_are_exact() {
        let input = b"INFO hi\r\n\nERROR boom\nlast";
        for chunk in 1..=input.len() {
            let mut framer = Framer::new(64);
            let mut got = Vec::new();
            for part in input.chunks(chunk) {
                framer.feed(part, |b, o| got.push((b.to_vec(), o)));
            }
            framer.finish(|b, o| got.push((b.to_vec(), o)));
            assert_eq!(
                got,
                vec![
                    (b"INFO hi".to_vec(), false),
                    (vec![], false),
                    (b"ERROR boom".to_vec(), false),
                    (b"last".to_vec(), false),
                ]
            );
        }
    }
}

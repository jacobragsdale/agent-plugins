//! An incremental `text/event-stream` parser: bytes in, each event's `data`
//! out as soon as its blank line arrives.

#[derive(Debug, Default)]
pub(super) struct SseParser {
    /// Bytes of the line not yet ended.
    pending: Vec<u8>,
    /// The current event's `data` lines, joined with `\n`.
    data: Option<String>,
    started: bool,
}

impl SseParser {
    /// Feeds a chunk and returns the data of every event it completed. Lines
    /// may end in CRLF, LF, or CR, and may be split anywhere across chunks.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(chunk);
        let mut events = Vec::new();
        let mut consumed = 0;
        while let Some(offset) = self.pending[consumed..]
            .iter()
            .position(|byte| *byte == b'\n' || *byte == b'\r')
        {
            let end = consumed + offset;
            let mut next = end + 1;
            if self.pending[end] == b'\r' {
                // A CR at the end of the chunk may be the first half of CRLF.
                match self.pending.get(next) {
                    None => break,
                    Some(b'\n') => next += 1,
                    Some(_) => {}
                }
            }
            let line = String::from_utf8_lossy(&self.pending[consumed..end]).into_owned();
            consumed = next;
            if let Some(data) = self.line(&line) {
                events.push(data);
            }
        }
        self.pending.drain(..consumed);
        events
    }

    fn line(&mut self, line: &str) -> Option<String> {
        let line = if self.started {
            line
        } else {
            self.started = true;
            line.strip_prefix('\u{feff}').unwrap_or(line)
        };
        if line.is_empty() {
            return self.data.take().filter(|data| !data.trim().is_empty());
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = line.split_once(':').map_or((line, ""), |(field, value)| {
            (field, value.strip_prefix(' ').unwrap_or(value))
        });
        // `event`, `id`, and `retry` do not change what is forwarded.
        if field == "data" {
            match &mut self.data {
                Some(data) => {
                    data.push('\n');
                    data.push_str(value);
                }
                None => self.data = Some(value.to_string()),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::SseParser;

    #[test]
    fn events_split_anywhere_across_chunks_come_out_whole() {
        let stream = "event: message\r\nid: 7\r\ndata: {\"a\":1}\r\n\r\n: keep-alive\r\n\r\ndata: {\"b\":\r\ndata: 2}\r\n\r\n";
        for split in 0..stream.len() {
            let mut parser = SseParser::default();
            let mut events = parser.feed(&stream.as_bytes()[..split]);
            events.extend(parser.feed(&stream.as_bytes()[split..]));
            assert_eq!(events, ["{\"a\":1}", "{\"b\":\n2}"], "split at {split}");
        }
    }

    #[test]
    fn bare_cr_and_lf_line_ends_and_fields_without_a_space() {
        let mut parser = SseParser::default();
        assert_eq!(
            parser.feed(b"\xef\xbb\xbfdata:{\"x\":1}\r\rdata: {\"y\":2}\n\n"),
            ["{\"x\":1}", "{\"y\":2}"]
        );
    }

    #[test]
    fn an_event_without_its_blank_line_or_data_is_not_dispatched() {
        let mut parser = SseParser::default();
        assert!(parser.feed(b"id: 1\ndata:\n\nretry: 10\n\n").is_empty());
        assert!(parser.feed(b"data: {\"late\":true}\n").is_empty());
    }
}

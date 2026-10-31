/// Decodes UTF-8 arriving in arbitrary chunks. A read can end mid-character, so an
/// incomplete tail is held for the next chunk instead of becoming replacement chars.
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decode(&mut self, bytes: &[u8]) -> String {
        let joined;
        let mut rest = if self.pending.is_empty() {
            bytes
        } else {
            let mut buf = std::mem::take(&mut self.pending);
            buf.extend_from_slice(bytes);
            joined = buf;
            joined.as_slice()
        };

        let mut out = String::with_capacity(rest.len());
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    out.push_str(valid);
                    return out;
                }
                Err(e) => {
                    let (valid, tail) = rest.split_at(e.valid_up_to());
                    // valid_up_to guarantees this prefix is UTF-8
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match e.error_len() {
                        Some(bad) => {
                            out.push(char::REPLACEMENT_CHARACTER);
                            rest = &tail[bad..];
                        }
                        None => {
                            self.pending = tail.to_vec();
                            return out;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_split_across_reads_stays_whole() {
        let text = "──❯ héllo 🙂──";
        let bytes = text.as_bytes();
        for split in 0..=bytes.len() {
            let mut stream = Utf8Stream::new();
            let mut out = stream.decode(&bytes[..split]);
            out.push_str(&stream.decode(&bytes[split..]));
            assert_eq!(out, text, "split at byte {split}");
        }
    }

    #[test]
    fn survives_one_byte_at_a_time() {
        let text = "─🙂é";
        let mut stream = Utf8Stream::new();
        let out: String = text.bytes().map(|b| stream.decode(&[b])).collect();
        assert_eq!(out, text);
    }

    #[test]
    fn really_invalid_bytes_still_become_replacement_chars() {
        let mut stream = Utf8Stream::new();
        assert_eq!(stream.decode(b"a\xFFb"), "a\u{FFFD}b");
        // A lead byte followed by something that can't continue it isn't "incomplete"
        assert_eq!(stream.decode(b"\xE2x"), "\u{FFFD}x");
        assert_eq!(stream.decode(b"ok"), "ok");
    }

    #[test]
    fn a_held_partial_that_turns_out_invalid_does_not_stall_the_stream() {
        let mut stream = Utf8Stream::new();
        assert_eq!(stream.decode(b"\xE2\x94"), "");
        assert_eq!(stream.decode(b"x"), "\u{FFFD}x");
    }
}

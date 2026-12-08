//! Byte-level decoding of a PDS stream into messages and argument tokens.
//! See docs/PDS_FORMAT.md.

use std::collections::HashMap;

use crate::opcodes;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Int(i64),
    Str(Vec<u8>),
    List(Vec<Token>),
    Frac(Box<Token>, Box<Token>),
    /// Bit string: n bits packed into ceil(n/8) bytes (bitmap rows).
    Bits(u32, Vec<u8>),
    /// 0xa0-0xbf: kind and unsigned value (meaning not yet known).
    Tagged(u8, u32),
    /// 0xc0-0xc9: reference to a stored macro parameter.
    Ref(u8),
    Null,
}

impl Token {
    pub fn int(&self) -> Option<i64> {
        match self {
            Token::Int(v) => Some(*v),
            Token::Null => Some(0),
            Token::Frac(a, b) => {
                let (a, b) = (a.int()?, b.int()?);
                if b != 0 { Some(a / b) } else { None }
            }
            _ => None,
        }
    }
    pub fn float(&self) -> Option<f64> {
        match self {
            Token::Frac(a, b) => Some(a.int()? as f64 / b.int()? as f64),
            Token::Str(s) => {
                // spacing tokens such as "500/1" arrive as strings
                let t = std::str::from_utf8(s).ok()?;
                if let Some((a, b)) = t.split_once('/') {
                    Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?)
                } else {
                    t.trim().parse().ok()
                }
            }
            other => other.int().map(|v| v as f64),
        }
    }
    pub fn text(&self) -> Option<String> {
        match self {
            Token::Str(s) => Some(s.iter().map(|&b| b as char).collect()),
            _ => None,
        }
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Token::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn list(&self) -> Option<&[Token]> {
        match self {
            Token::List(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Message {
    pub offset: usize,
    pub code: u16,
    pub args: Vec<Token>,
    /// For DefMacro: the stored body.
    pub body: Vec<Message>,
}

impl Message {
    pub fn name(&self) -> &'static str {
        opcodes::name(self.code)
    }
    pub fn int(&self, i: usize) -> i64 {
        self.args.get(i).and_then(Token::int).unwrap_or(0)
    }
    pub fn opt_int(&self, i: usize) -> Option<i64> {
        match self.args.get(i) {
            Some(Token::Null) | None => None,
            Some(t) => t.int(),
        }
    }
    pub fn text(&self, i: usize) -> String {
        self.args.get(i).and_then(Token::text).unwrap_or_default()
    }
}

#[derive(Debug)]
pub enum DecodeError {
    Eof(usize),
    BadToken(u8, usize),
    MacroWithoutBegin(usize),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            DecodeError::Eof(p) => write!(f, "unexpected end of file at byte {p}"),
            DecodeError::BadToken(t, p) => write!(f, "invalid token 0x{t:02x} at byte {p}"),
            DecodeError::MacroWithoutBegin(p) => write!(f, "DefMacro without MacroBegin at byte {p}"),
        }
    }
}

impl std::error::Error for DecodeError {}

pub struct Reader<'a> {
    d: &'a [u8],
    pub p: usize,
    /// Bytes per frame, needed for FrameDataOld: by curve, frame name and frame number.
    curves: HashMap<String, usize>,
    frames: HashMap<String, usize>,
    bound: HashMap<i64, usize>,
}

impl<'a> Reader<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Reader { d, p: 0, curves: HashMap::new(), frames: HashMap::new(), bound: HashMap::new() }
    }
    fn byte(&mut self) -> Result<u8, DecodeError> {
        let b = *self.d.get(self.p).ok_or(DecodeError::Eof(self.p))?;
        self.p += 1;
        Ok(b)
    }
    fn raw(&mut self, n: usize) -> Result<Vec<u8>, DecodeError> {
        if self.p + n > self.d.len() {
            return Err(DecodeError::Eof(self.p));
        }
        let v = self.d[self.p..self.p + n].to_vec();
        self.p += n;
        Ok(v)
    }
    fn uint(&mut self, n: usize) -> Result<u64, DecodeError> {
        let mut v = 0u64;
        for _ in 0..n {
            v = (v << 8) | self.byte()? as u64;
        }
        Ok(v)
    }
    fn sint(&mut self, n: usize) -> Result<i64, DecodeError> {
        let v = self.uint(n)?;
        let shift = 64 - 8 * n as u32;
        Ok(((v << shift) as i64) >> shift)
    }
    fn peek(&self) -> Option<u8> {
        self.d.get(self.p).copied()
    }

    pub fn token(&mut self) -> Result<Token, DecodeError> {
        let at = self.p;
        let t = self.byte()?;
        Ok(match t {
            0x82 => { let n = self.byte()? as usize; self.list(n)? }
            0x83 => { let n = self.sint(2)?.max(0) as usize; self.list(n)? }
            0x84 => { let n = self.byte()? as usize; Token::Str(self.raw(n)?) }
            0x85 => { let n = self.sint(2)?.max(0) as usize; Token::Str(self.raw(n)?) }
            0x86 => { let n = self.byte()? as u32; self.bits(n)? }
            0x87 => { let n = self.sint(2)?.max(0) as u32; self.bits(n)? }
            0x89 => { let n = self.sint(3)?.max(0) as u32; self.bits(n)? }
            0x88 => { let a = self.token()?; let b = self.token()?; Token::Frac(Box::new(a), Box::new(b)) }
            0x8c..=0x8f => Token::Int(self.uint((t - 0x8b) as usize)? as i64),
            0x90..=0x93 => Token::Int(self.sint((t - 0x8f) as usize)?),
            0x98..=0x9f => Token::Str(self.raw((t - 0x97) as usize)?),
            0xa0..=0xbf => Token::Tagged(t - 0x9f, self.uint(((t - 0x98) / 8) as usize)? as u32),
            0xc0..=0xc9 => Token::Ref(t - 0xc0),
            0xe0..=0xfe => Token::Int(t as i64 - 0xef),
            0xff => Token::Null,
            _ => return Err(DecodeError::BadToken(t, at)),
        })
    }
    fn list(&mut self, n: usize) -> Result<Token, DecodeError> {
        let mut v = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            v.push(self.token()?);
        }
        Ok(Token::List(v))
    }
    fn bits(&mut self, n: u32) -> Result<Token, DecodeError> {
        Ok(Token::Bits(n, self.raw(n.div_ceil(8) as usize)?))
    }

    fn code(&mut self) -> Result<u16, DecodeError> {
        let b = self.byte()?;
        Ok(match b {
            1 => 0x80 + self.byte()? as u16,
            2 => self.uint(2)? as u16,
            _ => b as u16,
        })
    }

    /// Next top-level message; arguments run until the next byte below 0x81.
    pub fn message(&mut self) -> Result<Option<Message>, DecodeError> {
        let offset = self.p;
        let Some(b) = self.peek() else { return Ok(None) };
        if b >= 0x80 {
            // stray argument byte: skip it as a no-op message
            self.p += 1;
            return Ok(Some(Message { offset, code: 0, args: vec![], body: vec![] }));
        }
        let code = self.code()?;
        if code == 5 {
            let name = self.token()?;
            if self.byte()? != 0xce {
                return Err(DecodeError::MacroWithoutBegin(offset));
            }
            let body = self.macro_body()?;
            return Ok(Some(Message { offset, code, args: vec![name], body }));
        }
        let mut args = Vec::new();
        if opcodes::name(code) == "FrameDataOld" {
            // [frame, index] and then the samples themselves, without a string token
            args.push(self.token()?);
            args.push(self.token()?);
            let n = match &args[0] {
                Token::Str(_) => args[0].text().and_then(|f| self.frames.get(&f)).copied(),
                t => t.int().and_then(|i| self.bound.get(&i)).copied(),
            };
            args.push(Token::Str(self.raw(n.unwrap_or(0))?));
            return Ok(Some(Message { offset, code, args, body: vec![] }));
        }
        while matches!(self.peek(), Some(x) if x > 0x80) {
            args.push(self.token()?);
        }
        let m = Message { offset, code, args, body: vec![] };
        self.learn_layout(&m);
        Ok(Some(m))
    }

    fn learn_layout(&mut self, m: &Message) {
        // sample types 0x8c-0x8f and 0x90-0x93 are 1 to 4 bytes wide
        let width = |t: i64| ((t & 3) + 1) as usize;
        match m.name() {
            "DefVCurve" => drop(self.curves.insert(m.text(0), width(m.int(2)))),
            "DefDipChannel" => drop(self.curves.insert(m.text(0), width(m.int(1)))),
            "DefHCurve" => drop(self.curves.insert(m.text(0), width(m.int(2)) * m.int(1).max(1) as usize)),
            "DefFrame" => {
                let list = m.args.get(2).and_then(Token::list).unwrap_or(&[]);
                let n = list.iter().filter_map(Token::text).filter_map(|c| self.curves.get(&c)).sum();
                self.frames.insert(m.text(0), n);
            }
            "BindFrame" => {
                if let Some(&n) = self.frames.get(&m.text(0)) {
                    self.bound.insert(m.int(1), n);
                }
            }
            _ => {}
        }
    }

    /// Inside a macro each message takes exactly the table's argument count.
    fn macro_body(&mut self) -> Result<Vec<Message>, DecodeError> {
        let mut body = Vec::new();
        loop {
            let offset = self.p;
            let b = self.byte()?;
            if b == 0xcf {
                return Ok(body);
            }
            let code = match b {
                1 => 0x80 + self.byte()? as u16,
                2 => { self.byte()?; 0x100 + self.byte()? as u16 }
                _ => b as u16,
            };
            let n = opcodes::arg_count(code).max(0) as usize;
            let mut args = Vec::with_capacity(n);
            for _ in 0..n {
                args.push(self.token()?);
            }
            body.push(Message { offset, code, args, body: vec![] });
        }
    }
}

/// Decode a whole stream.
pub fn decode(data: &[u8]) -> Result<Vec<Message>, DecodeError> {
    let mut r = Reader::new(data);
    let mut out = Vec::new();
    while let Some(m) = r.message()? {
        out.push(m);
    }
    Ok(out)
}

/// Like `decode`, but a file that is still being written may end in the middle of a command:
/// everything before that counts. Returns whether it did.
pub fn decode_part(data: &[u8]) -> Result<(Vec<Message>, bool), DecodeError> {
    let mut r = Reader::new(data);
    let mut out: Vec<Message> = Vec::new();
    loop {
        match r.message() {
            Ok(Some(m)) => out.push(m),
            Ok(None) => return Ok((out, false)),
            Err(DecodeError::Eof(_)) if out.iter().take(200).any(|m| m.name() == "PDSVersion" || m.name().starts_with("LogDirection")) => return Ok((out, true)),
            Err(e) => return Err(e),
        }
    }
}

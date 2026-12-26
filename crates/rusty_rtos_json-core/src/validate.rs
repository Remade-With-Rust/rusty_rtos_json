//! `JSON_Validate`: coreJSON's strict ECMA-404 validator, over a byte slice.
//!
//! A transcription of `core_json.c` v3.3.1 (`cffa492`), which is a ladder of
//! `skip*` scanners each advancing a cursor. The shape is kept because the
//! shape IS the specification: coreJSON's acceptances and rejections fall out
//! of exactly where each scanner gives up, and a "tidier" parser would be a
//! different parser.
//!
//! Zero allocation, no recursion, `no_std`, `forbid(unsafe)`. Nesting is
//! bounded by an explicit stack of [`MAX_DEPTH`], as the C bounds it.
//!
//! # Measured before it was written
//!
//! coreJSON scores **100 %** on JSONTestSuite: 95 of 95 `y_` files accepted,
//! 188 of 188 `n_` files rejected. So "agree with the C" and "pass the suite"
//! are the same target here, which was worth establishing rather than
//! assuming — if the C had failed the suite anywhere, those two goals would
//! have pulled apart and one of them would have had to give.
//!
//! The 35 `i_` files, where the standard leaves the answer to the
//! implementation, are the interesting ones: coreJSON accepts 10 and rejects
//! 25. Being *a* JSON parser does not determine those; being *coreJSON* does,
//! and they are where a transcription drifts first.

/// `JSON_MAX_DEPTH`. The C's default, and the reason there is no recursion.
pub const MAX_DEPTH: usize = 32;

/// `JSONStatus_t`, for the subset [`validate`] can answer with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validity {
    /// `JSONSuccess`: valid and complete.
    Valid,
    /// `JSONIllegalDocument`: invalid or malformed.
    Illegal,
    /// `JSONMaxDepthExceeded`.
    MaxDepthExceeded,
    /// `JSONPartial`: valid so far, but the buffer ends mid-document.
    Partial,
    /// `JSONBadParameter`: an empty buffer.
    BadParameter,
}

// ---- the character classes, which are the C's macros ---------------------

/// `isspace_`, and it is JSON's whitespace rather than C's: space, tab,
/// newline and carriage return only. A vertical tab or form feed is NOT
/// whitespace to ECMA-404, and `isspace()` from `<ctype.h>` would say it was.
///
/// # Four comparisons, and they beat both clever forms
///
/// This looks like the textbook place for a bitmask or a lookup table, and
/// it is not. The first comparison is the MOST COMMON byte, so a document
/// full of whitespace answers in one instruction; a form without a branch
/// has no common case to be fast for. Measured, both instruments:
///
/// | form | `json-ir` | `search-ir` |
/// |---|---:|---:|
/// | these four comparisons | baseline | baseline |
/// | a 64-bit mask, `c < 64 && (SPACE >> c) & 1` | **+1.42%** | -0.77% |
/// | a generated `[bool; 256]`, one load | **+2.77%** | -0.32% |
///
/// The mask's split sign is the short-circuit stating itself: better where
/// whitespace is rare, worse where it is common. Contrast [`byte_class`],
/// where a table DID win -- three range checks with no dominant first arm
/// have no short-circuit to lose.
const fn is_space(c: u8) -> bool {
    c == b' ' || c == b'\t' || c == b'\n' || c == b'\r'
}

/// `isascii_`.
const fn is_ascii(c: u8) -> bool {
    c <= 0x7F
}

/// `iscntrl_`: an ASCII control character, which a string may not contain
/// unescaped.
const fn is_cntrl(c: u8) -> bool {
    is_ascii(c) && c < b' '
}

/// `isdigit_`.
const fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

///
/// `[` is 0x5B and `{` is 0x7B, one bit apart, so `(c | 0x20) == b'{'` is
/// exactly this test in one fewer operation. It measured **+1.22% on
/// `json-ir`** and +0.08% on `search-ir` -- worse on both. LLVM already
/// has the pair and picks its own encoding; folding the bit by hand only
/// took the choice away. Recorded so it is not re-derived.
const fn is_open_bracket(c: u8) -> bool {
    c == b'{' || c == b'['
}

const fn is_close_bracket(c: u8) -> bool {
    c == b'}' || c == b']'
}

/// The byte at `i`, or `None` past the end. Every scanner reads through this,
/// so "past the end" is a value rather than a panic.
///
/// # This is defence in depth, and it was measured
///
/// Replacing the body with `Some(buf[i])` -- a panic on any read past the end
/// -- leaves all eleven tests passing, including 20,000 fuzz documents, every
/// truncation of six valid documents, every single-byte corruption of a
/// seventh, and all 318 corpus files. So no caller reads out of bounds today:
/// every scanner establishes `i < len` first.
///
/// The `Option` stays anyway, because that property holds only while every
/// caller is right, and a scanner edited later would lose it silently. The two
/// places where the bound is genuinely load-bearing are
/// [`skip_literal`]'s slice and the depth stack in [`validate`]; poisoning
/// either one panics immediately.
pub(crate) fn at(buf: &[u8], i: usize) -> Option<u8> {
    buf.get(i).copied()
}

// ---- the scanners --------------------------------------------------------

/// `skipSpace`, answering with the byte it stops on.
///
/// Most tokens have no space in front of them, and every byte above a space
/// ends the skip, so one comparison settles those. The run itself is out of
/// line: it was inlined into the collection walker at four places, and its
/// constants sat in registers the walk wanted.
#[inline(always)]
pub(crate) fn token(buf: &[u8], i: &mut usize) -> Option<u8> {
    match at(buf, *i) {
        Some(c) if c > b' ' => Some(c),
        None => None,
        Some(_) => {
            *i = space_run(buf, *i);
            at(buf, *i)
        }
    }
}

/// [`token`] where one space is as likely as none: a writer that spaces its
/// output puts one there, so it is not worth a call.
///
/// The validator asks for it everywhere but in front of a comma, where the
/// writers that space their output put nothing either. There it takes 15% off a
/// document that has one, and costs a compact one 1% to 3%.
#[inline(always)]
pub(crate) fn token_or_spaced(buf: &[u8], i: &mut usize) -> Option<u8> {
    // The token itself is asked for first, so a compact document pays nothing.
    let c = at(buf, *i)?;
    if c > b' ' {
        return Some(c);
    }
    if c == b' ' {
        *i = i.wrapping_add(1);
        if let Some(after) = at(buf, *i).filter(|after| *after > b' ') {
            return Some(after);
        }
    }
    *i = space_run(buf, *i);
    at(buf, *i)
}

/// `skipSpace`.
#[inline(always)]
pub(crate) fn skip_space(buf: &[u8], start: &mut usize) {
    token(buf, start);
}

/// The end of the run of whitespace at `from`.
///
/// Four bytes to a bound, and one load to class each: a line break and its
/// indentation is three or four bytes with tabs and five to thirteen with
/// spaces, and the four comparisons of [`is_space`] are slowest for a carriage
/// return, which is in every one of them where lines end in CRLF.
#[inline(never)]
fn space_run(buf: &[u8], from: usize) -> usize {
    let mut i = from;
    while let Some([a, b, c, d]) = buf.get(i..).and_then(<[u8]>::first_chunk::<4>) {
        if byte_class(*a) & SPACE == 0 {
            return i;
        }
        if byte_class(*b) & SPACE == 0 {
            return i.wrapping_add(1);
        }
        if byte_class(*c) & SPACE == 0 {
            return i.wrapping_add(2);
        }
        if byte_class(*d) & SPACE == 0 {
            return i.wrapping_add(3);
        }
        i = i.wrapping_add(4);
    }
    while at(buf, i).is_some_and(is_space) {
        i = i.wrapping_add(1);
    }
    i
}

/// `10xxxxxx`: a continuation byte. As a signed byte, the lowest quarter.
const fn is_continuation(c: u8) -> bool {
    (c as i8) < -0x40
}

/// `skipUTF8MultiByte`: past a run of multi-byte sequences, or `from` if one of
/// them is not legal.
///
/// The C decodes the value and then asks whether the encoding was the shortest
/// (`shortestUTF8`) and the value a legal scalar. Both answers are already in
/// the first two bytes, so nothing is decoded here:
///
/// * `C0`, `C1` and a second byte below `A0` after `E0`, or below `90` after
///   `F0`, are the over-long forms. Refusing those is a security property and
///   not a nicety: they smuggle an ASCII character past a filter.
/// * a second byte from `A0` up after `ED` is a surrogate.
/// * `F5` and up, or a second byte from `90` up after `F4`, is past U+10FFFF.
///
/// It stays for the whole run, because text in most of the world's scripts is
/// one, and every return to the string loop sets its eight-byte run up again.
///
/// Out of line on purpose. Inlined, its registers are claimed in every frame
/// that scans a string, including for the strings that are entirely ASCII. See
/// the note on [`skip_escape`], which has to leave with it.
#[inline(never)]
fn skip_utf8_multibyte(buf: &[u8], from: usize) -> usize {
    let mut i = from;
    while let Some(lead) = at(buf, i) {
        if lead < 0xC2 {
            // ASCII ends the run. The rest are continuation bytes with nothing
            // to continue, and the two over-long leads.
            return if is_ascii(lead) { i } else { from };
        }
        i = i.wrapping_add(1);
        let Some(second) = at(buf, i) else {
            return from;
        };
        if !is_continuation(second) {
            return from;
        }
        i = i.wrapping_add(1);
        if lead < 0xE0 {
            continue;
        }
        if !at(buf, i).is_some_and(is_continuation) {
            return from;
        }
        i = i.wrapping_add(1);
        if lead < 0xF0 {
            if (lead == 0xE0 && second < 0xA0) || (lead == 0xED && second >= 0xA0) {
                return from;
            }
            continue;
        }
        if !at(buf, i).is_some_and(is_continuation)
            || lead > 0xF4
            || (lead == 0xF0 && second < 0x90)
            || (lead == 0xF4 && second >= 0x90)
        {
            return from;
        }
        i = i.wrapping_add(1);
    }
    i
}

/// `NOT_A_HEX_CHAR`.
const NOT_A_HEX_CHAR: u8 = 0x10;

/// The rule `hexToInt` encodes, kept as the table's GENERATOR and its oracle.
///
/// Each arm's own range is what makes its arithmetic total: the subtraction
/// cannot go below zero and the sum cannot pass 15. The saturating forms say
/// so to the compiler as well as to the reader.
const fn hex_value(c: u8) -> u8 {
    match c {
        b'a'..=b'f' => c.saturating_sub(b'a').saturating_add(10),
        b'A'..=b'F' => c.saturating_sub(b'A').saturating_add(10),
        b'0'..=b'9' => c.saturating_sub(b'0'),
        _ => NOT_A_HEX_CHAR,
    }
}

/// Every byte's hex value, or [`NOT_A_HEX_CHAR`], with [`ESCAPE_LETTER`] on
/// the eight bytes that follow a backslash and [`SPACE`] on the four that are
/// whitespace.
///
/// **Generated from [`hex_value`]**, so the table and the rule it encodes
/// cannot drift apart -- a hand-typed table is the classic way to ship a
/// parser that accepts one byte it should not.
const fn build_hex() -> [u8; 256] {
    let mut table = [NOT_A_HEX_CHAR; 256];
    let mut c = 0usize;
    while c < 256 {
        // Indexing a fixed 256-entry array by a counter the loop condition
        // has just proven below 256. `get_mut` is not const here, and a
        // const initialiser cannot panic at run time in any case.
        #[allow(clippy::indexing_slicing)]
        {
            table[c] = hex_value(c as u8);
            if matches!(
                c as u8,
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't'
            ) {
                table[c] |= ESCAPE_LETTER;
            }
            if is_space(c as u8) {
                table[c] |= SPACE;
            }
        }
        c = c.saturating_add(1);
    }
    table
}

/// See [`build_hex`].
static HEX: [u8; 256] = build_hex();

/// Set in [`HEX`] for the eight bytes that make a two-byte escape after a
/// backslash. A hex value uses the low five bits, so this rides in the same
/// table, which does not grow.
const ESCAPE_LETTER: u8 = 0x40;

/// Set in [`HEX`] for the four bytes [`is_space`] names. It is the sign bit, so
/// asking for it is the branch and nothing in front of it.
const SPACE: u8 = 0x80;

/// `hexToInt`, as one load: the hex value in the low five bits,
/// [`ESCAPE_LETTER`], and [`SPACE`].
///
/// The three range arms this replaces cost a comparison pair each, and a
/// `\uXXXX` pays them four times -- eight across a surrogate pair. That went
/// unseen while the only instrument was one whose documents carry no escape.
#[inline]
fn byte_class(c: u8) -> u8 {
    // `u8 as usize` is below 256 and the table is 256 long, so the fallback is
    // unreachable. Answering "not a hex char" rather than panicking is what
    // keeps this crate's no-panic property a property.
    HEX.get(c as usize).copied().unwrap_or(NOT_A_HEX_CHAR)
}

/// The top two of the four hex digits of the `\uXXXX` at `escape`, or `None`
/// if any of the four is not one.
///
/// Two digits are enough, because the value is only ever asked whether it is a
/// surrogate, and they answer: `D8..=DB` is a high one and `DC..=DF` a low one.
///
/// Seven bytes and not six, which is the C's `end < max`: the escape must be
/// followed by at least one more byte, and it always is, because a string
/// still needs its closing quote. The first two are the backslash and the `u`,
/// which the caller has read.
///
/// `NOT_A_HEX_CHAR` is `0x10` and every real value is `0x0..=0xF`, so bit four
/// is set exactly when a digit is not hex. OR the four together and that one
/// bit answers for all of them.
#[inline(always)]
fn hex_digits(buf: &[u8], escape: usize) -> Option<u8> {
    let [_, _, a, b, c, d, _] = buf.get(escape..)?.first_chunk::<7>()?;
    // `b` and `f` carry `ESCAPE_LETTER` too. It is not the bit tested here, and
    // the shift drops it from the first digit and the mask from the second.
    let (a, b) = (byte_class(*a), byte_class(*b));
    if (a | b | byte_class(*c) | byte_class(*d)) & NOT_A_HEX_CHAR != 0 {
        return None;
    }
    Some((a << 4) | (b & 0xF))
}

/// `skipHexEscape`: one escape, or a surrogate PAIR. Answers `from` when it
/// is neither.
///
/// A high surrogate must be followed by a low one, and a lone low surrogate is
/// refused outright. That is stricter than "any four hex digits" and it is
/// where several `i_` files in JSONTestSuite land.
fn skip_hex_escape(buf: &[u8], from: usize) -> usize {
    let Some(first) = hex_digits(buf, from) else {
        return from;
    };
    let next = from.wrapping_add(6);
    if first & 0xF8 != 0xD8 {
        return next;
    }
    if first < 0xDC
        && at(buf, next) == Some(b'\\')
        && at(buf, next.wrapping_add(1)) == Some(b'u')
        && hex_digits(buf, next).is_some_and(|second| second & 0xFC == 0xDC)
    {
        return next.wrapping_add(6);
    }
    from
}

/// `skipEscape`: past the escape at `from`, whose backslash the caller has
/// read, or `from` if it is not a legal one.
///
/// Out of line on purpose. The `u` arm's digits and surrogate pairing need
/// registers, and in line they are claimed in every frame that scans a string,
/// escape or no escape. It only pays if [`skip_utf8_multibyte`] goes with it.
#[inline(never)]
fn skip_escape(buf: &[u8], from: usize) -> usize {
    match at(buf, from.wrapping_add(1)) {
        Some(b'u') => skip_hex_escape(buf, from),
        Some(c) if byte_class(c) & ESCAPE_LETTER != 0 => from.wrapping_add(2),
        _ => from,
    }
}

/// Whether a byte ends a run of ordinary string bytes: the closing quote, an
/// escape, a control character, or the first byte of a multi-byte sequence.
///
/// As a signed byte, both the control characters and everything from 0x80 up
/// are below a space, so one comparison covers the two.
#[inline(always)]
const fn ends_run(c: u8) -> bool {
    (c as i8) < b' ' as i8 || c == b'"' || c == b'\\'
}

/// `skipString`.
#[inline(always)]
pub(crate) fn skip_string(buf: &[u8], start: &mut usize) -> bool {
    at(buf, *start) == Some(b'"') && string_body(buf, start)
}

/// The body of [`skip_string`], once the caller has read the opening quote.
///
/// Ordinary bytes go eight to a bound. The byte that ends a run, and the last
/// few bytes of the document, take the arms below one at a time. The eight
/// are written out because the same loop through `position`, or over copied
/// bytes, measured as giving most of the gain back.
///
/// In line on purpose: a call per string costs more than it saves on every
/// document with short keys.
#[inline(always)]
fn string_body(buf: &[u8], start: &mut usize) -> bool {
    let mut i = start.wrapping_add(1);
    loop {
        while let Some([a, b, c, d, e, f, g, h]) = buf.get(i..).and_then(<[u8]>::first_chunk::<8>) {
            if ends_run(*a) {
                break;
            }
            if ends_run(*b) {
                i = i.wrapping_add(1);
                break;
            }
            if ends_run(*c) {
                i = i.wrapping_add(2);
                break;
            }
            if ends_run(*d) {
                i = i.wrapping_add(3);
                break;
            }
            if ends_run(*e) {
                i = i.wrapping_add(4);
                break;
            }
            if ends_run(*f) {
                i = i.wrapping_add(5);
                break;
            }
            if ends_run(*g) {
                i = i.wrapping_add(6);
                break;
            }
            if ends_run(*h) {
                i = i.wrapping_add(7);
                break;
            }
            i = i.wrapping_add(8);
        }
        let next = match at(buf, i) {
            Some(b'"') => {
                *start = i.wrapping_add(1);
                return true;
            }
            Some(b'\\') => skip_escape(buf, i),
            // An unescaped control character is not allowed.
            Some(c) if is_cntrl(c) => return false,
            // `skipUTF8`: an ASCII byte is its own encoding.
            Some(c) if is_ascii(c) => i.wrapping_add(1),
            Some(_) => skip_utf8_multibyte(buf, i),
            None => return false,
        };
        if next == i {
            return false;
        }
        i = next;
    }
}

/// `skipLiteral`.
fn skip_literal(buf: &[u8], start: &mut usize, literal: &[u8]) -> bool {
    let from = *start;
    let end = from.saturating_add(literal.len());
    let Some(slice) = buf.get(from..end) else {
        return false;
    };
    if slice == literal {
        *start = end;
        return true;
    }
    false
}

/// The largest value an array index may reach: `MAX_INDEX_VALUE`, which the
/// C's header defines as `0x7FFFFFF7`, or 2^31 - 9.
pub(crate) const MAX_INDEX_VALUE: i32 = 0x7FFF_FFF7;

/// `MAX_FACTOR`: the largest accumulator that can still take another digit.
const MAX_FACTOR: i32 = MAX_INDEX_VALUE / 10;

/// `skipDigits`, including the `outValue` half.
///
/// [`validate`] never asks for the value, but `multiSearch` reads an array
/// index with it, and the overflow behaviour is load-bearing there: once the
/// accumulator passes `MAX_FACTOR` the C latches it to **-1** and stops
/// accumulating, and a negative index is what makes `[99999999999999999999]`
/// a `BadParameter` rather than a wrapped-around lookup.
///
/// Returns `None` when there were no digits at all (the C's `false`), and
/// otherwise the accumulated value, which may be -1.
pub(crate) fn skip_digits_value(buf: &[u8], start: &mut usize) -> Option<i32> {
    let from = *start;
    let mut i = from;
    let mut value: i32 = 0;

    while i < buf.len() {
        let Some(c) = at(buf, i) else { break };
        if !is_digit(c) {
            break;
        }

        if value > -1 {
            let n = i32::from(c & 0xF);
            value = if value <= MAX_FACTOR {
                value.saturating_mul(10).saturating_add(n)
            } else {
                -1
            };
        }

        i = i.saturating_add(1);
    }

    if i > from {
        *start = i;
        return Some(value);
    }
    None
}

/// `skipDigits` with `outValue == NULL`: the end of the digits at `from`, which
/// is `from` when there are none, and the byte that ended them.
#[inline(always)]
fn digits_end(buf: &[u8], from: usize) -> (usize, Option<u8>) {
    let mut rest = buf.get(from..).unwrap_or(&[]);
    while let [b'0'..=b'9', tail @ ..] = rest {
        rest = tail;
    }
    (buf.len().wrapping_sub(rest.len()), rest.first().copied())
}

/// `skipNumber`, with `skipDecimals` and `skipExponent` in it.
///
/// `first` is the byte at `*start`, a `-` or a digit, which chose this scanner.
///
/// JSON disallows superfluous leading zeroes, so a leading zero is a whole
/// integer part on its own. The dot and the exponent marker are consumed only
/// when digits FOLLOW them, so `1.` leaves the cursor on the dot, `1e` on the
/// `e`, and the document fails there.
///
/// In line on purpose: out of line it pays a call and a frame for every
/// number.
#[inline(always)]
fn skip_number(buf: &[u8], first: u8, start: &mut usize) -> bool {
    let mut i = *start;
    let mut c = Some(first);
    if first == b'-' {
        i = i.wrapping_add(1);
        c = at(buf, i);
    }
    i = i.wrapping_add(1);
    // The byte that ends one part is the byte that names the next.
    let mut next;
    match c {
        Some(b'0') => next = at(buf, i),
        Some(b'1'..=b'9') => (i, next) = digits_end(buf, i),
        _ => return false,
    }
    if next == Some(b'.') {
        let digits = i.wrapping_add(1);
        let (end, after) = digits_end(buf, digits);
        if end > digits {
            i = end;
            next = after;
        }
    }
    if matches!(next, Some(b'e' | b'E')) {
        let mut digits = i.wrapping_add(1);
        if matches!(at(buf, digits), Some(b'-' | b'+')) {
            digits = digits.wrapping_add(1);
        }
        let (end, _) = digits_end(buf, digits);
        if end > digits {
            i = end;
        }
    }
    *start = i;
    true
}

/// `skipAnyScalar`, out of line. The callers that want it in line call
/// [`any_scalar`] instead.
pub(crate) fn skip_any_scalar(buf: &[u8], start: &mut usize) -> bool {
    any_scalar(buf, at(buf, *start), start)
}

/// The body of [`skip_any_scalar`], for the call sites that want it in line.
///
/// # Why this is split at all
///
/// One function has one body, so an inlining decision on it is made once and
/// then serves every caller -- and here the callers do not agree. Forcing it
/// in line everywhere costs search-ir 3,972,988 while taking 1,105,466 off
/// json-ir, and leaving it out of line everywhere is the reverse. Neither
/// instrument is wrong; they call it from different places.
///
/// Splitting the body from the symbol hands the choice back to each site.
/// The two below -- the array and object scalar walks, which is the whole of
/// what `validate` does -- take it in line, and so does `array_search`, whose
/// elements are mostly scalars. `next_value` in the query walk
/// keeps the call, and that is where the 3,972,988 was. Both instruments
/// then win: search-ir -669,013 and json-ir -1,117,915.
#[inline(always)]
pub(crate) fn any_scalar(buf: &[u8], first: Option<u8>, start: &mut usize) -> bool {
    // One dispatch on the first byte instead of up to three failed parses.
    // JSON is unambiguous at the first character, so at most one of these can
    // succeed: `skip_string` needs `"`, each literal needs its own initial,
    // and `skip_number` needs `-` or a digit. The chain this replaces
    // tried the string, then all three literals, then the number -- so every
    // number paid for a failed string parse and three slice comparisons
    // before it began.
    //
    // `skipAnyLiteral` is folded in rather than called. It was the same
    // dispatch one level down -- it read this byte again and matched it into
    // the same three arms -- and the byte that says "this is a literal" is
    // the byte that says which literal it is.
    //
    // Byte-identical by construction: each of the three writes `*start` only
    // on success, so a parse that cannot match leaves nothing behind, and not
    // running it is invisible to everything downstream.
    //
    // And no guard on the bound: past the end the read answers `None`.
    //
    // `first` is the byte at `*start`, which every caller has just read.
    match first {
        Some(b'"') => string_body(buf, start),
        Some(b't') => skip_literal(buf, start, b"true"),
        Some(b'f') => skip_literal(buf, start, b"false"),
        Some(b'n') => skip_literal(buf, start, b"null"),
        Some(c @ (b'-' | b'0'..=b'9')) => skip_number(buf, c, start),
        _ => false,
    }
}

/// `skipSpaceAndComma`: true only when a comma is followed by more content.
///
/// A comma before a closing bracket answers false, which is what makes a
/// trailing comma illegal.
#[inline]
pub(crate) fn skip_space_and_comma(buf: &[u8], start: &mut usize) -> bool {
    after_comma(buf, start).is_some()
}

/// [`skip_space_and_comma`], answering with the byte the content starts on.
#[inline(always)]
fn after_comma(buf: &[u8], start: &mut usize) -> Option<u8> {
    // The comma first, then the space that may stand in front of it.
    if at(buf, *start) != Some(b',') && token(buf, start) != Some(b',') {
        return None;
    }
    let mut i = start.wrapping_add(1);
    let next = token_or_spaced(buf, &mut i).filter(|c| !is_close_bracket(*c))?;
    *start = i;
    Some(next)
}

/// `skipArrayScalars`.
///
/// In line on purpose, and with [`skip_object_scalars`]: `skip_scalars` is
/// the only caller of either, it has already skipped the space and read the
/// byte that chose between them, and out of line each one re-established
/// that behind a call and a frame. Worth -994,800 on search-ir on its own
/// and -2,432,600 on json-ir.
#[inline(always)]
fn skip_array_scalars(buf: &[u8], first: u8, start: &mut usize) -> bool {
    let mut i = *start;
    let mut ret = true;
    let mut c = first;

    loop {
        // An element that opens a collection is not a scalar, so the scalar
        // attempt could only answer false and leave `i` where it is -- which
        // is the same state this break leaves. `skipCollection`'s stack is
        // what handles it, exactly as it does when the parse fails.
        if is_open_bracket(c) || !any_scalar(buf, Some(c), &mut i) {
            break;
        }
        match after_comma(buf, &mut i) {
            Some(next) => c = next,
            None => {
                // After a scalar there must be either a comma with more
                // content, or the closing bracket.
                ret = at(buf, i) == Some(b']');
                break;
            }
        }
    }

    *start = i;
    ret
}

/// `skipObjectScalars`.
///
/// In line on purpose; see [`skip_array_scalars`]. Worth -2,550,612 on
/// search-ir on its own and -598,770 on json-ir.
#[inline(always)]
fn skip_object_scalars(buf: &[u8], first: u8, start: &mut usize) -> bool {
    let mut i = *start;
    let mut c = first;

    loop {
        if c != b'"' || !string_body(buf, &mut i) {
            return false;
        }
        // The colon is nearly always the next byte, so it is asked for before
        // the space that may stand in front of it.
        if at(buf, i) != Some(b':') && token_or_spaced(buf, &mut i).is_some_and(|c| c != b':') {
            return false;
        }
        i = i.wrapping_add(1);
        let value = token_or_spaced(buf, &mut i);

        // A nested collection: hand back to `skipCollection`.
        if value.is_some_and(is_open_bracket) {
            *start = i;
            return true;
        }
        if !any_scalar(buf, value, &mut i) {
            return false;
        }

        let next = after_comma(buf, &mut i);
        *start = i;
        let Some(next) = next else {
            return true;
        };
        c = next;
    }
}

/// `skipScalars`.
///
/// In line on purpose. `skip_collection` is its only caller, from two sites,
/// and left out of line it was paying six callee-saved pushes, six pops and
/// a call on every one of them to decide whether a collection has contents.
/// It is a big function and LLVM declined on size; the frame is the reason
/// to overrule that.
///
/// The same attribute on `skip_any_scalar` costs 3,972,988 on search-ir
/// while taking 1,105,466 off json-ir, and on `skip_collection` it costs
/// both. Neither is here.
#[inline(always)]
fn skip_scalars(buf: &[u8], start: &mut usize, close: u8) -> bool {
    let Some(c) = token_or_spaced(buf, start) else {
        return true;
    };
    if c == close {
        return true;
    }
    if close == b']' {
        skip_array_scalars(buf, c, start)
    } else {
        skip_object_scalars(buf, c, start)
    }
}

/// `skipCollection`: the explicit stack that replaces recursion.
///
/// The C stacks OPENERS and asks, at each closing bracket, whether the two
/// match. This stacks the closing bracket each level is waiting for, with the
/// innermost one in `close`: `isMatchingBracket_` is then one comparison, and
/// so is the test for an empty collection. Both pairs are two apart in ASCII
/// -- `[` `]` are 0x5B 0x5D and `{` `}` are 0x7B 0x7D -- so the closer is the
/// opener plus two.
pub(crate) fn skip_collection(buf: &[u8], start: &mut usize) -> Validity {
    // The closers of the enclosing levels; the innermost is in `close`.
    let mut stack = [0u8; MAX_DEPTH];
    let mut depth = 0usize;
    // Outside every level nothing closes. A NUL in the input does equal this,
    // and the depth test below refuses it.
    let mut close = 0u8;
    let mut i = *start;
    let mut ret = Validity::Partial;

    while let Some(c) = at(buf, i) {
        i = i.wrapping_add(1);
        if c == close {
            if depth < 2 {
                ret = if depth == 1 {
                    Validity::Valid
                } else {
                    Validity::Illegal
                };
                break;
            }
            depth = depth.wrapping_sub(1);
            close = stack.get(depth).copied().unwrap_or(0);
            if !skip_space_and_comma(buf, &mut i) {
                // After closing a nested collection with no comma, the only
                // legal next byte is the outer collection's own close.
                if at(buf, i).is_some_and(|n| n != close) {
                    ret = Validity::Illegal;
                    break;
                }
                continue;
            }
        } else if is_open_bracket(c) {
            let Some(slot) = stack.get_mut(depth) else {
                ret = Validity::MaxDepthExceeded;
                break;
            };
            *slot = close;
            depth = depth.wrapping_add(1);
            close = c.wrapping_add(2);
        } else {
            ret = Validity::Illegal;
            break;
        }
        if !skip_scalars(buf, &mut i, close) {
            ret = Validity::Illegal;
            break;
        }
    }

    if ret == Validity::Valid {
        *start = i;
    }
    ret
}

/// `JSON_Validate`: is this a complete, valid JSON document?
///
/// Strict ECMA-404, as coreJSON is strict: no trailing commas, no leading
/// zeroes, no unescaped control characters in strings, no over-long UTF-8, no
/// lone surrogates, and nesting no deeper than [`MAX_DEPTH`].
///
/// A **scalar at the top level is valid** — `42` and `"hi"` are documents —
/// which is ECMA-404 and not the older RFC 4627 rule that a document must be
/// an object or an array. The C makes that switchable with
/// `JSON_VALIDATE_COLLECTIONS_ONLY`; this follows the default.
#[must_use]
pub fn validate(buf: &[u8]) -> Validity {
    let max = buf.len();
    if max == 0 {
        // `JSONBadParameter` for `max == 0`. There is no null pointer to
        // report here, which is the one status this port cannot produce.
        return Validity::BadParameter;
    }

    let mut i = 0usize;
    skip_space(buf, &mut i);

    // A document that opens a collection cannot be a scalar, so the scalar
    // attempt is one the dispatch could only answer false to. The compiler
    // cannot know that; the grammar does.
    let mut ret = if at(buf, i).is_some_and(is_open_bracket) {
        skip_collection(buf, &mut i)
    } else if skip_any_scalar(buf, &mut i) {
        Validity::Valid
    } else {
        skip_collection(buf, &mut i)
    };

    if ret == Validity::Valid && i < max {
        skip_space(buf, &mut i);
        if i != max {
            ret = Validity::Illegal;
        }
    }

    ret
}

/// Whether [`validate`] accepts this document.
///
/// The convenience the differential and the test suite both want: coreJSON
/// distinguishes four kinds of "no", and a corpus only asks "yes or no".
#[must_use]
pub fn is_valid(buf: &[u8]) -> bool {
    validate(buf) == Validity::Valid
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
    use super::*;

    /// The table IS the rule, for every byte there is.
    ///
    /// [`HEX`] is generated from [`hex_value`] in a `const` block, so this
    /// cannot fail while that stays true -- which is the point. It fails the
    /// moment somebody replaces the generator with a hand-typed table, and a
    /// hand-typed table accepting one byte it should not is the classic way
    /// to ship a parser that disagrees with its reference.
    #[test]
    fn the_hex_table_is_the_rule_for_every_one_of_the_256_bytes() {
        for c in 0..=u8::MAX {
            assert_eq!(
                byte_class(c) & 0x1F,
                hex_value(c),
                "the table and the rule disagree about {c:#04x}"
            );
        }
    }

    /// The table's whitespace is the four comparisons, for every byte.
    #[test]
    fn the_table_and_the_comparisons_agree_on_whitespace() {
        let space = (0..=u8::MAX).filter(|c| byte_class(*c) & SPACE != 0);
        assert!(space.eq(*b"\t\n\r "));
        assert!((0..=u8::MAX).all(|c| is_space(c) == (byte_class(c) & SPACE != 0)));
    }

    /// [`space_run`] against the plain reading of `skipSpace`, from every place
    /// in every string of up to six bytes over whitespace, a control character
    /// that is not, a NUL, and a token.
    #[test]
    fn a_run_of_space_ends_where_a_plain_scan_ends() {
        const ALPHABET: [u8; 7] = *b" \t\n\r\x0b\0,";
        for len in 0..=6u32 {
            for n in 0..7usize.pow(len) {
                let mut buf = [0u8; 6];
                let mut rest = n;
                for b in buf.iter_mut().take(len as usize) {
                    *b = ALPHABET[rest % 7];
                    rest /= 7;
                }
                let buf = &buf[..len as usize];
                for from in 0..=buf.len() {
                    let end = (from..buf.len())
                        .find(|&i| !is_space(buf[i]))
                        .unwrap_or(buf.len());
                    assert_eq!(space_run(buf, from), end, "{buf:?} from {from}");
                    for skip in [token, token_or_spaced] {
                        let mut i = from;
                        assert_eq!(skip(buf, &mut i), buf.get(end).copied(), "{buf:?}");
                        assert_eq!(i, end, "{buf:?} from {from}");
                    }
                }
            }
        }
    }

    /// Exactly 22 bytes are hex digits, and nothing else is.
    ///
    /// Stated as a count as well as a rule, because a count is the cheapest
    /// thing to get wrong by one.
    #[test]
    fn exactly_twenty_two_bytes_are_hex_digits() {
        let hex = (0..=u8::MAX).filter(|c| byte_class(*c) & 0x1F != NOT_A_HEX_CHAR);
        assert_eq!(hex.count(), 22, "10 digits plus a-f plus A-F");
    }

    /// **A gate gap this closes.** A non-hex byte inside a `\u` escape must be
    /// refused.
    ///
    /// JSONTestSuite has no file that distinguishes this: deliberately
    /// poisoning `hex_value` to accept `g` left all 318 files agreeing with
    /// coreJSON and every other test in the crate passing. The corpus is a
    /// conformance corpus, not a proof that every byte class is separated.
    #[test]
    fn a_non_hex_byte_in_an_escape_is_refused() {
        // Every position in the four digits, so none of them is unchecked.
        for bad in [
            br#"{"a":"\ug000"}"#.as_slice(),
            br#"{"a":"\u0g00"}"#.as_slice(),
            br#"{"a":"\u00g0"}"#.as_slice(),
            br#"{"a":"\u000g"}"#.as_slice(),
        ] {
            assert!(
                !is_valid(bad),
                "a non-hex digit was accepted: {}",
                core::str::from_utf8(bad).unwrap_or("<not utf8>")
            );
        }
        // And the same shape WITH four real digits is accepted, so the test
        // above is rejecting the digit and not the surrounding document.
        assert!(is_valid(br#"{"a":"\u0041"}"#.as_slice()));
    }

    /// Every one of the 65,536 `\uXXXX` escapes, in both cases: legal alone
    /// exactly when it is not a surrogate.
    ///
    /// The table now carries a second fact in its high bit, and a probe that
    /// let that bit reach the surrogate test refused `\u5b00` with all 318
    /// corpus files and the query trace still agreeing. This is what sees it.
    #[test]
    fn every_escaped_code_unit_is_legal_unless_it_is_a_surrogate() {
        for unit in 0..=u16::MAX {
            let mut lower = *b"\"\\u0000\"";
            let mut upper = lower;
            for (k, shift) in [12, 8, 4, 0].into_iter().enumerate() {
                let digit = usize::from(unit >> shift) & 0xF;
                lower[k + 3] = b"0123456789abcdef"[digit];
                upper[k + 3] = b"0123456789ABCDEF"[digit];
            }
            let legal = !(0xD800..=0xDFFF).contains(&unit);
            assert_eq!(is_valid(&lower), legal, "\\u{unit:04x}");
            assert_eq!(is_valid(&upper), legal, "\\u{unit:04X}");
        }
    }

    /// The eight two-byte escapes, and no ninth.
    #[test]
    fn exactly_eight_letters_follow_a_backslash() {
        let legal = (0..=u8::MAX).filter(|c| is_valid(&[b'"', b'\\', *c, b'"']));
        assert!(legal.eq(*b"\"/\\bfnrt"));
    }
}

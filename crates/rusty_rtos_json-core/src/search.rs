//! `JSON_SearchConst` and `JSON_Iterate`: the query half of coreJSON.
//!
//! The validator answers one question about a whole document. This answers
//! questions about its *parts*, and it does so **without building anything** —
//! no tree, no allocation, no copy. A query returns a sub-slice of the buffer
//! the caller already has, which is why coreJSON exists at all on a part with
//! 64 KiB of RAM.
//!
//! # Indices, not pointers
//!
//! The C hands back a `const char *` into the caller's buffer and a length.
//! Here the same answer is a `&[u8]` borrowed from the input, so the lifetime
//! that the C leaves to the reader's care is checked by the compiler instead.
//! Internally everything is an index, per the family rule: handles are
//! indices, never pointers.
//!
//! # Two refusal types rather than one
//!
//! The C has a single `JSONStatus_t` and each function documents the subset it
//! can return. [`search`] can only ever answer `NotFound` or `BadParameter`,
//! and [`iterate`] adds `IllegalDocument`, so they get different types and the
//! impossible variant is not there to be matched on. That is the same move the
//! validator makes with [`Validity`](crate::Validity), and the same one
//! `heap_1` makes by refusing to have a `free`.
//!
//! # This does NOT validate first
//!
//! Neither does the C. A query walks whatever bytes it is given, so a
//! malformed document produces a refusal or a partial answer rather than a
//! diagnosis. Call [`validate`](crate::validate) if you need one. The
//! differential leans on this deliberately: it runs both entry points over all
//! 188 deliberately-malformed corpus files, because walking a broken document
//! is exactly where a reimplementation runs off the end.

use crate::validate::{
    Validity, any_scalar, at, skip_any_scalar, skip_collection, skip_digits_value, skip_space,
    skip_space_and_comma, skip_string, token, token_or_spaced,
};

/// `JSON_QUERY_KEY_SEPARATOR`, the character between the parts of a query.
pub const QUERY_KEY_SEPARATOR: u8 = b'.';

/// `JSONTypes_t`, for the types a found value can actually have.
///
/// The C's enum also carries `JSONInvalid`, which is what its callers use to
/// initialise the out-parameter before the call. Nothing here ever returns it,
/// so it is not a variant: a [`Match`] always has a real type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A quoted string. The quotes are stripped from [`Match::value`].
    String,
    /// Any number, including negative and exponent forms.
    Number,
    /// `true`.
    True,
    /// `false`.
    False,
    /// `null`.
    Null,
    /// An object, reported whole, braces included.
    Object,
    /// An array, reported whole, brackets included.
    Array,
}

/// `getType`: the type of a value, from its first byte alone.
///
/// Anything that is not one of the six punctuation or literal starts is a
/// number — the C does not check, because by the time a value has been
/// scanned it is already known to be one of the seven.
const fn kind_of(c: u8) -> Kind {
    match c {
        b'"' => Kind::String,
        b'{' => Kind::Object,
        b'[' => Kind::Array,
        b't' => Kind::True,
        b'f' => Kind::False,
        b'n' => Kind::Null,
        _ => Kind::Number,
    }
}

/// Why a [`search`] found nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotFound {
    /// `JSONNotFound`: the document is walkable and the query is not in it.
    Missing,
    /// `JSONBadParameter`: an empty buffer, an empty query, a query with an
    /// empty part or a trailing separator, or an array index that is
    /// malformed or too large to be one.
    BadQuery,
}

/// Why an [`iterate`] stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// `JSONNotFound`: the collection has no further values.
    Exhausted,
    /// `JSONIllegalDocument`: the buffer does not begin with `[` or `{`.
    NotACollection,
    /// `JSONBadParameter`: an empty buffer, or a cursor outside it.
    BadCursor,
}

/// A value found by [`search`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match<'a> {
    /// Where the value starts in the buffer that was searched.
    ///
    /// For a [`Kind::String`] this is the first byte **inside** the quotes,
    /// matching the C, which advances the pointer and shortens the length by
    /// two so that a caller gets the text rather than the literal.
    pub offset: usize,
    /// The value itself, borrowed from the buffer that was searched.
    pub value: &'a [u8],
    /// What kind of value it is.
    pub kind: Kind,
}

/// One key-value pair, or one array element, from [`iterate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair<'a> {
    /// The key, with its quotes stripped — or `None` for an array element.
    ///
    /// The C signals "no key" with a NULL pointer, and derives it from the key
    /// index being zero. That conflation is harmless there because an object's
    /// first key can never start at offset 0 (a `{` precedes it), and it is
    /// reproduced here exactly rather than improved on.
    pub key: Option<&'a [u8]>,
    /// Where the key starts, or 0 when there is none.
    ///
    /// The C hands back a pointer and leaves the caller to subtract; carrying
    /// the index means nobody has to do pointer arithmetic to find out where
    /// a key was. The first version of the differential did exactly that, and
    /// needing it was the sign this field was missing.
    pub key_offset: usize,
    /// Where the value starts, with the same string adjustment as [`Match`].
    pub offset: usize,
    /// The value itself.
    pub value: &'a [u8],
    /// What kind of value it is.
    pub kind: Kind,
}

// ---- the walkers ---------------------------------------------------------
//
// Cursors wrap rather than saturate. Each one is at most the buffer's length, a
// string that was scanned is at least its two quotes long, and every read and
// slice is checked, so a wrap could only end in a refusal.

/// `nextValue`: the next value, scalar or collection, and where it ends.
fn next_value(buf: &[u8], start: &mut usize) -> Option<(usize, usize)> {
    let mut i = *start;
    let value_start = i;

    // A scalar first, then a collection, which is the C's order.
    //
    // It was worth claiming that the order MATTERS, and it does not: swapping
    // these two leaves all 3,089 lines of the query differential identical,
    // across 30 documents and all 318 corpus files. The two scanners are
    // disjoint on their first byte and neither moves the cursor when it
    // fails, which is what makes the order free -- and
    // `the_two_scanners_are_disjoint` below pins both halves of that, so it
    // stays a property rather than a coincidence.
    // A value that opens a collection is not a scalar, and the note above is
    // what makes splitting on the first byte free: the two scanners are
    // disjoint on it and neither moves the cursor when it fails.
    //
    // So each arm asks only the scanner that can still say yes. The bracket
    // case skips a scalar attempt that could only answer false; the other
    // case skips a collection attempt that could only answer false, because
    // `skip_collection` reads that same byte, finds it is neither bracket --
    // it does not skip space and has no other way in -- and stops at
    // `Illegal`. `a_collection_must_open_with_a_bracket` pins that.
    let found = match at(buf, i) {
        Some(b'{' | b'[') => skip_collection(buf, &mut i) == Validity::Valid,
        _ => skip_any_scalar(buf, &mut i),
    };

    if !found {
        return None;
    }

    *start = i;
    Some((value_start, i.wrapping_sub(value_start)))
}

/// The colon of a pair, and the space around it.
#[inline(always)]
fn skip_colon(buf: &[u8], start: &mut usize) -> bool {
    // The colon is nearly always the next byte, so it is asked for before the
    // space that may stand in front of it.
    if at(buf, *start) != Some(b':') && token(buf, start) != Some(b':') {
        return false;
    }
    *start = start.wrapping_add(1);
    token_or_spaced(buf, start);
    true
}

/// Where `key` next stands in quotes at or after `from`: the index of its first
/// byte, or `None` when no key from there on can match.
///
/// [`object_search`] matches a key by its RAW bytes -- it never unescapes one --
/// and those bytes stand between a pair of quotes. So a matching key means the
/// bytes `"key"`, quotes included, are in the buffer. Two things follow, and
/// both are PROOFS rather than predictions, so neither can change an answer:
///
/// * where they do not appear, no key matches and the walk can only answer
///   `NotFound::Missing`;
/// * a key in front of the first place they appear is not the one, whatever its
///   length, so the walk compares an index instead of the bytes.
///
/// # It reads one byte in every few
///
/// This is Horspool's search. It looks at the byte where the closing quote
/// would be; a byte that is nowhere in `"key"` rules out every place the key
/// could start up to there, and any other moves it on to line up with its last
/// place in the key. The low five bits stand for the byte, which can only make
/// a step shorter, and only the last [`KEY_TAIL`] bytes of a key are entered,
/// so a long key is cheap to enter.
///
/// A key of one or two bytes makes steps too short to pay for the table:
/// [`near_key`] looks for those.
#[inline(never)]
fn next_key(hay: &[u8], from: usize, key: &[u8]) -> Option<usize> {
    const SLOTS: usize = 32;
    const SLOT: u8 = 31;
    /// More than this is not worth entering, and it keeps a step in a byte.
    const KEY_TAIL: usize = 8;

    // The last pair of an object leaves no room for another key, and an object
    // of one pair is common. It is not worth entering the key to find that out.
    if from.wrapping_add(1).wrapping_add(key.len()) >= hay.len() {
        return None;
    }
    if key.len() < 3 {
        return near_key(hay, from, key);
    }
    let tail = key.get(key.len().saturating_sub(KEY_TAIL)..)?;
    // From the closing quote back to the last byte of the key is one, to the
    // first byte of the tail `whole`, and to the opening quote one more. That
    // last one only stands there when the tail is the whole key.
    let whole = tail.len() as u8;
    let quote = whole.wrapping_add(1);
    let mut steps = [quote.wrapping_add(u8::from(tail.len() == key.len())); SLOTS];
    // `SLOT` keeps every index below `SLOTS`.
    #[allow(clippy::indexing_slicing)]
    let slot = |steps: &mut [u8; SLOTS], c: u8, step: u8| {
        core::mem::replace(&mut steps[usize::from(c & SLOT)], step)
    };
    let mut step = whole;
    for &c in tail {
        slot(&mut steps, c, step);
        step = step.wrapping_sub(1);
    }
    // Zero marks the byte that may be the closing quote.
    let onward = slot(&mut steps, b'"', 0).min(quote);

    let mut end = from.wrapping_add(1).wrapping_add(key.len());
    loop {
        #[allow(clippy::indexing_slicing)]
        let step = steps[usize::from(at(hay, end)? & SLOT)];
        end = end.wrapping_add(usize::from(step));
        if step == 0 {
            let start = end.wrapping_sub(key.len());
            if at(hay, end) == Some(b'"')
                && at(hay, start.wrapping_sub(1)) == Some(b'"')
                && hay
                    .get(start..end)
                    .is_some_and(|found| found.iter().eq(key))
            {
                return Some(start);
            }
            end = end.wrapping_add(usize::from(onward));
        }
    }
}

/// [`next_key`] without a table: every byte is asked whether it is the first one
/// of the key with a quote in front of it, eight to a bound.
///
/// The two are asked together, because each stop costs more than several bytes
/// read, and the first byte of a key alone can be common in the document: a
/// letter in a sentence, a digit in a digest, or a value made of nothing else.
#[inline(never)]
fn near_key(hay: &[u8], from: usize, key: &[u8]) -> Option<usize> {
    let first = *key.first()?;
    // The index of the opening quote.
    let mut i = from;
    loop {
        let rest = hay.get(i..)?;
        if let Some([a, b, c, d, e, f, g, h, j]) = rest.first_chunk::<9>() {
            if *b == first && *a == b'"' {
            } else if *c == first && *b == b'"' {
                i = i.wrapping_add(1);
            } else if *d == first && *c == b'"' {
                i = i.wrapping_add(2);
            } else if *e == first && *d == b'"' {
                i = i.wrapping_add(3);
            } else if *f == first && *e == b'"' {
                i = i.wrapping_add(4);
            } else if *g == first && *f == b'"' {
                i = i.wrapping_add(5);
            } else if *h == first && *g == b'"' {
                i = i.wrapping_add(6);
            } else if *j == first && *h == b'"' {
                i = i.wrapping_add(7);
            } else {
                i = i.wrapping_add(8);
                continue;
            }
        } else {
            let [a, b] = rest.first_chunk::<2>()?;
            if !(*b == first && *a == b'"') {
                i = i.wrapping_add(1);
                continue;
            }
        }
        let start = i.wrapping_add(1);
        let end = start.wrapping_add(key.len());
        if at(hay, end)? == b'"'
            && hay
                .get(start..end)
                .is_some_and(|found| found.iter().eq(key))
        {
            return Some(start);
        }
        i = start;
    }
}

/// `objectSearch`: the value for a key, by walking the pairs in order.
///
/// The first match wins, so a document with duplicate keys answers with the
/// earlier one. That is the C's behaviour and it is worth knowing, because
/// ECMA-404 does not say which should win.
///
/// A key is settled before its value is read. The first one is compared, and
/// from then on [`next_key`] says where the match can be, so an object that
/// does not hold the key is left without walking its values.
fn object_search(buf: &[u8], query: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0usize;
    if token(buf, &mut i) != Some(b'{') {
        return None;
    }
    i = i.wrapping_add(1);
    skip_space(buf, &mut i);

    // No key before this one can match. Nothing is known at the start, and a
    // key never starts at zero, because its quote does not.
    let mut next = 0usize;
    loop {
        let key = i.wrapping_add(1);
        if !skip_string(buf, &mut i) {
            return None;
        }
        let end = i.wrapping_sub(1);
        if key > next {
            // Compared in line: most keys differ in the first byte, and a call
            // to `memcmp` costs more than that.
            let same = buf
                .get(key..end)
                .is_some_and(|k| k.len() == query.len() && k.iter().eq(query));
            next = if same {
                key
            } else {
                // Between this key's closing quote and the next key's opening
                // one stand a colon, a value and a comma: three bytes or more.
                next_key(buf, end.wrapping_add(4), query)?
            };
        }
        if !skip_colon(buf, &mut i) {
            return None;
        }
        let found = next_value(buf, &mut i)?;
        // The length is still asked: a query with a quote or a backslash in it
        // can stand in quotes where the string has a different end.
        if key == next && end.wrapping_sub(key) == query.len() {
            return Some(found);
        }
        if !skip_space_and_comma(buf, &mut i) {
            return None;
        }
    }
}

/// `arraySearch`: the value at an index, by counting values in order.
///
/// The elements in front of it are mostly small scalars, and each one used to
/// cost a call and its frame. They are scanned in line here.
fn array_search(buf: &[u8], query_index: u32) -> Option<(usize, usize)> {
    let mut i = 0usize;
    if token(buf, &mut i) != Some(b'[') {
        return None;
    }
    i = i.wrapping_add(1);
    let mut first = token(buf, &mut i);

    // Counted down, so there is no index to overflow: the C stops at
    // `UINT32_MAX` elements, and an index is never above `MAX_INDEX_VALUE`.
    let mut left = query_index;
    loop {
        let start = i;
        let found = match first {
            Some(b'{' | b'[') => {
                // Lent a cursor of its own: one that a call can reach stays in
                // memory for the whole walk, and most elements are scalars.
                let mut end = i;
                let valid = skip_collection(buf, &mut end) == Validity::Valid;
                i = end;
                valid
            }
            _ => any_scalar(buf, first, &mut i),
        };
        if !found {
            return None;
        }
        if left == 0 {
            return Some((start, i.wrapping_sub(start)));
        }
        if !skip_space_and_comma(buf, &mut i) {
            return None;
        }
        left = left.wrapping_sub(1);
        first = at(buf, i);
    }
}

/// `skipQueryPart`: everything up to the next separator or `[`.
///
/// Returns the part's length, or `None` if it would be empty — which is how
/// `.a` and `a..b` are refused.
fn skip_query_part(query: &[u8], start: &mut usize) -> Option<usize> {
    let from = *start;
    let mut i = from;

    while i < query.len() {
        match at(query, i) {
            Some(c) if c != QUERY_KEY_SEPARATOR && c != b'[' => i = i.wrapping_add(1),
            _ => break,
        }
    }

    if i > from {
        *start = i;
        return Some(i.wrapping_sub(from));
    }
    None
}

/// `multiSearch`: walk the query's parts, narrowing the buffer at each one.
///
/// The narrowing is the whole trick, and it is easy to transcribe wrongly:
/// `length` is both the size of the sub-buffer being searched **and** the
/// place the found value's length is written back to, so each part searches
/// only inside what the previous part found.
fn multi_search(buf: &[u8], query: &[u8]) -> Result<(usize, usize), NotFound> {
    let query_length = query.len();
    let mut i = 0usize;
    let mut start = 0usize;
    let mut length = buf.len();

    while i < query_length {
        // Each part searches the slice the last one found. This is always in
        // bounds: `start + length` only ever shrinks, because a found value
        // lies inside the buffer it was found in. The `else` is therefore
        // unreachable, and answering `Missing` rather than panicking is what
        // keeps the crate's no-panic property a property rather than a hope.
        let Some(sub) = buf.get(start..).and_then(|rest| rest.get(..length)) else {
            return Err(NotFound::Missing);
        };

        let found = if at(query, i) == Some(b'[') {
            i = i.wrapping_add(1);

            let query_index = skip_digits_value(query, &mut i).unwrap_or(-1);

            if query_index < 0 || at(query, i) != Some(b']') {
                return Err(NotFound::BadQuery);
            }

            i = i.wrapping_add(1);

            // `query_index` is non-negative and at most MAX_INDEX_VALUE, so
            // this conversion cannot lose anything.
            array_search(sub, query_index.unsigned_abs())
        } else {
            let query_start = i;

            let Some(key_length) = skip_query_part(query, &mut i) else {
                return Err(NotFound::BadQuery);
            };

            // The C's one-liner for "an empty key part or a trailing
            // separator": landing exactly one byte short of the end means the
            // remaining byte is a separator with nothing after it.
            if i == query_length.saturating_sub(1) {
                return Err(NotFound::BadQuery);
            }

            // Saturating: a range's far end, as in `object_search`.
            let Some(key) = query.get(query_start..query_start.saturating_add(key_length)) else {
                return Err(NotFound::BadQuery);
            };

            object_search(sub, key)
        };

        let Some((value, value_length)) = found else {
            return Err(NotFound::Missing);
        };

        start = start.wrapping_add(value);
        length = value_length;

        if at(query, i) == Some(QUERY_KEY_SEPARATOR) {
            i = i.wrapping_add(1);
        }
    }

    Ok((start, length))
}

// ---- the public surface --------------------------------------------------

/// `JSON_SearchConst`: find a value by a dotted, bracketed path.
///
/// `a.b` is the key `b` of the object at key `a`; `a[2]` is the third element
/// of the array at key `a`; `[0].x` is the key `x` of the first element of a
/// top-level array. A key containing a `.` or a `[` cannot be reached — the
/// query grammar has no escape, in the C or here.
///
/// A [`Kind::String`] match has its quotes stripped, so the value is the text.
/// Every other kind is reported exactly as it appears, which means an object
/// or array comes back whole and can be searched again.
///
/// # Errors
///
/// [`NotFound::BadQuery`] for an empty buffer or query, a query part that is
/// empty, a trailing separator, or an index that is malformed or too large.
/// [`NotFound::Missing`] when the query simply is not there.
///
/// ```
/// use rusty_rtos_json_core::search::{search, Kind};
///
/// let doc = br#"{"a":{"b":[10,20,{"c":"hi"}]}}"#;
/// assert_eq!(search(doc, b"a.b[1]").unwrap().value, b"20");
/// assert_eq!(search(doc, b"a.b[2].c").unwrap().kind, Kind::String);
/// assert_eq!(search(doc, b"a.b[2].c").unwrap().value, b"hi");
/// ```
pub fn search<'a>(buf: &'a [u8], query: &[u8]) -> Result<Match<'a>, NotFound> {
    if buf.is_empty() || query.is_empty() {
        return Err(NotFound::BadQuery);
    }

    let (value, length) = multi_search(buf, query)?;

    // A found value always starts inside the buffer, so this is the same
    // unreachable-by-construction branch as the one in `multi_search`.
    let Some(first) = at(buf, value) else {
        return Err(NotFound::Missing);
    };

    let kind = kind_of(first);
    let (offset, length) = if kind == Kind::String {
        // Strip the surrounding quotes. A string value came from `skipString`
        // so it always carries both, and the subtraction cannot go negative.
        (value.saturating_add(1), length.saturating_sub(2))
    } else {
        (value, length)
    };

    let Some(slice) = buf.get(offset..).and_then(|rest| rest.get(..length)) else {
        return Err(NotFound::Missing);
    };

    Ok(Match {
        offset,
        value: slice,
        kind,
    })
}

/// `JSON_Iterate`: the next element of a collection, carrying its own cursor.
///
/// `start` marks where the collection begins and `next` where to look; both
/// are updated. Pass them in as zero to begin. [`pairs`] wraps this as a Rust
/// iterator and is what most callers want; this exists because it is the C's
/// shape, and because the differential compares the cursors themselves.
///
/// # Errors
///
/// [`Stopped::BadCursor`] for an empty buffer or a cursor outside it,
/// [`Stopped::NotACollection`] if the buffer does not begin with `[` or `{`,
/// and [`Stopped::Exhausted`] when there is nothing further.
pub fn iterate<'a>(
    buf: &'a [u8],
    start: &mut usize,
    next: &mut usize,
) -> Result<Pair<'a>, Stopped> {
    let max = buf.len();

    if max == 0 || *start >= max || *next > max {
        return Err(Stopped::BadCursor);
    }

    let opener = token(buf, start);

    if *next <= *start {
        *next = start.saturating_add(1);
        skip_space(buf, next);
    }

    // The caller's cursor moves only when there is a pair to hand back.
    let mut i = *next;
    let (key, key_offset) = match opener {
        Some(b'[') => (None, 0),
        // `nextKeyValuePair`, up to the value.
        Some(b'{') => {
            let key = i.wrapping_add(1);
            if !skip_string(buf, &mut i) {
                return Err(Stopped::Exhausted);
            }
            let text = buf.get(key..i.wrapping_sub(1));
            if !skip_colon(buf, &mut i) {
                return Err(Stopped::Exhausted);
            }
            (text, key)
        }
        Some(_) => return Err(Stopped::NotACollection),
        // The space in front pushed `start` to the end.
        None => return Err(Stopped::Exhausted),
    };

    let value = i;
    let Some(first) = at(buf, value) else {
        return Err(Stopped::Exhausted);
    };
    // As in `array_search`: a scalar in line, and a lent cursor for the rest.
    let found = match first {
        b'{' | b'[' => {
            let mut end = i;
            let valid = skip_collection(buf, &mut end) == Validity::Valid;
            i = end;
            valid
        }
        _ => any_scalar(buf, Some(first), &mut i),
    };
    if !found {
        return Err(Stopped::Exhausted);
    }

    let kind = kind_of(first);
    let (offset, end) = if kind == Kind::String {
        // The quotes. A string that was scanned has both.
        (value.wrapping_add(1), i.wrapping_sub(1))
    } else {
        (value, i)
    };
    let Some(slice) = buf.get(offset..end) else {
        return Err(Stopped::Exhausted);
    };

    let _ = skip_space_and_comma(buf, &mut i);
    *next = i;

    Ok(Pair {
        key,
        key_offset,
        offset,
        value: slice,
        kind,
    })
}

/// The elements of a collection, as a Rust iterator.
///
/// This is [`iterate`] with its two cursors carried for you. It ends at the
/// first refusal of any kind, so a malformed document simply stops early
/// rather than reporting why — use [`iterate`] directly if the reason matters.
///
/// ```
/// use rusty_rtos_json_core::search::pairs;
///
/// let doc = br#"{"a":1,"b":"two","c":[3]}"#;
/// let keys: Vec<&[u8]> = pairs(doc).filter_map(|p| p.key).collect();
/// assert_eq!(keys, vec![&b"a"[..], b"b", b"c"]);
///
/// // An array yields values with no keys.
/// assert_eq!(pairs(b"[1,2,3]").count(), 3);
/// ```
#[derive(Debug, Clone)]
pub struct Pairs<'a> {
    buf: &'a [u8],
    start: usize,
    next: usize,
    done: bool,
}

/// Iterate the elements of a collection. See [`Pairs`].
#[must_use]
pub const fn pairs(buf: &[u8]) -> Pairs<'_> {
    Pairs {
        buf,
        start: 0,
        next: 0,
        done: false,
    }
}

impl<'a> Iterator for Pairs<'a> {
    type Item = Pair<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }

        match iterate(self.buf, &mut self.start, &mut self.next) {
            Ok(pair) => Some(pair),
            Err(_) => {
                self.done = true;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Why [`next_value`] asks only one scanner per first byte.
    ///
    /// `skip_collection` reads the byte at the cursor and takes one of three
    /// arms: `{` or `[` opens a level, a closing bracket at depth zero is
    /// illegal, and everything else is illegal too. It does not skip leading
    /// space and it has no other way in -- so it can only answer `Valid` for
    /// a buffer that opens with a bracket, and `next_value`'s other arm has
    /// already matched both of those away.
    ///
    /// The implication only runs one way: replacing the opener of `[1,2]`
    /// with `{` does not make it valid. So this asserts the direction it
    /// relies on and no more.
    #[test]
    fn a_collection_must_open_with_a_bracket() {
        const DOCS: [&[u8]; 5] = [b"{}", b"[]", b"{\"a\":1}", b"[1,2]", b"[{}]"];

        for doc in DOCS {
            let length = doc.len();
            let mut buf = [0u8; 8];
            assert!(length <= buf.len(), "a document here outgrew the buffer");
            let Some(slot) = buf.get_mut(..length) else {
                unreachable!("the assertion above covers this")
            };
            slot.copy_from_slice(doc);

            for first in 0u8..=u8::MAX {
                let Some(head) = buf.first_mut() else {
                    unreachable!("the buffer is never empty")
                };
                *head = first;

                let Some(input) = buf.get(..length) else {
                    unreachable!("length came from a slice of this buffer")
                };

                let mut at = 0usize;
                if skip_collection(input, &mut at) == Validity::Valid {
                    assert!(
                        first == b'{' || first == b'[',
                        "a collection was valid opening with {first:#04x}"
                    );
                }
            }
        }
    }

    /// Why [`next_value`] may try its two scanners in either order.
    ///
    /// This started as a poison that did not fire. Swapping the order changed
    /// nothing anywhere in the differential, so the comment claiming the order
    /// mattered was wrong. Two facts make it free, and an accidental property
    /// nobody checks is one edit away from being false:
    ///
    /// 1. the scanners are **disjoint** -- no input satisfies both;
    /// 2. a scanner that fails **does not move the cursor**, so the fallback
    ///    starts exactly where the first attempt did.
    ///
    /// Lose either one and the order becomes load-bearing silently.
    #[test]
    fn the_two_scanners_are_disjoint_and_do_not_move_on_failure() {
        const INPUTS: [&[u8]; 18] = [
            b"",
            b" ",
            b"[",
            b"]",
            b"{",
            b"}",
            b"[]",
            b"{}",
            b"[1,2]",
            b"{\"a\":1}",
            b"42",
            b"-0.5e3",
            b"\"s\"",
            b"true",
            b"false",
            b"null",
            b"[1,2",
            b"{\"a\":",
        ];

        for input in INPUTS {
            let mut scalar_at = 0usize;
            let scalar = skip_any_scalar(input, &mut scalar_at);

            let mut collection_at = 0usize;
            let collection = skip_collection(input, &mut collection_at) == Validity::Valid;

            assert!(
                !(scalar && collection),
                "both scanners claimed {input:?}, so the order WOULD matter"
            );

            if !scalar {
                assert_eq!(
                    scalar_at, 0,
                    "a failed scalar scan moved the cursor on {input:?}"
                );
            }
            if !collection {
                assert_eq!(
                    collection_at, 0,
                    "a failed collection scan moved the cursor on {input:?}"
                );
            }
        }
    }

    /// [`next_key`] against the plain reading of its contract, over an alphabet
    /// whose bytes share their low five bits with the quote.
    ///
    /// Buffers up to 120 bytes and keys of one to twelve, so both searches answer.
    #[test]
    fn the_key_search_agrees_with_a_plain_scan() {
        const ALPHABET: [u8; 6] = [b'"', b'"', b'b', b'B', 0x02, b'a'];
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut draw = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % n
        };
        let mut found = 0u32;
        for round in 0..200_000usize {
            let mut hay = [b'a'; 120];
            for b in &mut hay {
                *b = ALPHABET.get(draw(6)).copied().unwrap_or(b'a');
            }
            let hay = hay.get(..draw(121)).unwrap_or(&[]);
            let mut key = [0u8; 12];
            for b in &mut key {
                *b = ALPHABET.get(draw(6)).copied().unwrap_or(b'a');
            }
            let klen = 1 + round % 12;
            // Half of the keys are cut from the buffer, or long ones never hit.
            let cut = draw(121);
            let key = match hay.get(cut..cut + klen) {
                Some(cut) if round & 16 == 0 => cut,
                _ => key.get(..klen).unwrap_or(&[]),
            };
            let from = draw(6);
            let plain = (from + 1..hay.len()).find(|&i| {
                hay.get(i - 1) == Some(&b'"')
                    && hay.get(i + klen) == Some(&b'"')
                    && hay.get(i..i + klen) == Some(key)
            });
            assert_eq!(next_key(hay, from, key), plain, "{hay:?} {from} {key:?}");
            found += u32::from(plain.is_some());
        }
        assert!(found > 1_000, "only {found} keys were ever there");
    }

    /// `objectSearch` as the C has it: every key compared, nothing looked for.
    fn plain_object_search(buf: &[u8], query: &[u8]) -> Option<(usize, usize)> {
        let mut i = 0usize;
        if token(buf, &mut i) != Some(b'{') {
            return None;
        }
        i = i.wrapping_add(1);
        skip_space(buf, &mut i);
        loop {
            let key = i.wrapping_add(1);
            if !skip_string(buf, &mut i) {
                return None;
            }
            let same = buf.get(key..i.wrapping_sub(1)) == Some(query);
            if !skip_colon(buf, &mut i) {
                return None;
            }
            let found = next_value(buf, &mut i)?;
            if same {
                return Some(found);
            }
            if !skip_space_and_comma(buf, &mut i) {
                return None;
            }
        }
    }

    /// What is ruled out early was never there: small objects put together from
    /// pieces, most of them broken somewhere, answer as the plain walk does.
    #[test]
    fn a_search_that_skips_ahead_agrees_with_the_plain_walk() {
        const PIECES: [&[u8]; 16] = [
            b"\"a\":",
            b"\"a\":",
            b"\"b\":",
            b"\"bb\":",
            b"\"abab\":",
            b"1",
            b"\"a\"",
            b"\"\"",
            b"\"b\"",
            b"{\"a\":2}",
            b"[\"b\"]",
            b",",
            b",",
            b",",
            b" ",
            b"}",
        ];
        const KEYS: [&[u8]; 7] = [b"a", b"b", b"bb", b"abab", b"c", b"\"", b":"];
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut draw = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % n
        };
        let mut found = 0u32;
        for round in 0..200_000usize {
            let mut doc = vec![b'{'];
            for k in 0..draw(24) {
                // Half are in the order that is legal, up to the odd piece.
                let piece = match (round & 1, k % 3) {
                    (0, _) => draw(16),
                    _ if draw(24) == 0 => draw(16),
                    (_, 0) => draw(5),
                    (_, 1) => 5 + draw(6),
                    _ => 11,
                };
                doc.extend_from_slice(PIECES.get(piece).copied().unwrap_or(b""));
            }
            for key in KEYS {
                let plain = plain_object_search(&doc, key);
                assert_eq!(object_search(&doc, key), plain, "{doc:?} {key:?}");
                found += u32::from(plain.is_some());
            }
        }
        assert!(found > 50_000, "only {found} keys were ever there");
    }
}

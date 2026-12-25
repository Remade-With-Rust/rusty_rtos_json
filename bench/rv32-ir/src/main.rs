//! rv32imac instruction rows for `rusty_rtos_json-core`.
//!
//! Twenty rows, each one shape of document or query, so a change that helps one
//! shape and costs another shows both. Every row folds EVERY observable of
//! every answer (status, offsets, lengths, kind) into its anchor, and every
//! document and query goes in through `black_box`.
//!
//! * `v_*`  `validate`: compact and pretty documents, one row per token class,
//!   deep nesting, and refusals.
//! * `q_*`  `search`: hits, misses, long keys, deep paths, array indices and
//!   malformed queries.
//! * `i_*`  `iterate` driven until it refuses.
#![no_std]
#![no_main]
use panic_halt as _;
use riscv as _;
mod rig;
use core::hint::black_box;
use rig::{fold, pass, row};
use rusty_rtos_json_core::{NotFound, Stopped, Validity, iterate, search, validate};

const REPS: u32 = if cfg!(feature = "tiny") { 2 } else { 50 };
const SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// A device shadow, as it goes over the wire.
const SHADOW: &[u8] = br#"{"state":{"desired":{"led":true,"fan":"auto","setpoint":21.5,"schedule":[6,8,18,22]},"reported":{"led":false,"fan":"auto","setpoint":20.0,"schedule":[6,8,18,22],"fw":"1.4.2"}},"metadata":{"desired":{"led":{"timestamp":1700000000},"fan":{"timestamp":1700000003}}},"version":1042,"timestamp":1700000012,"clientToken":"dev-7f3a"}"#;

/// The same kind of document, indented, as a file on flash.
const PRETTY: &[u8] = b"{\n    \"name\": \"kairos\",\n    \"network\": {\n        \"ssid\": \"lab\",\n        \"dhcp\": true,\n        \"dns\": [\n            \"1.1.1.1\",\n            \"9.9.9.9\"\n        ]\n    },\n    \"tasks\": [\n        {\n            \"id\": 1,\n            \"prio\": 5\n        },\n        {\n            \"id\": 2,\n            \"prio\": 3\n        }\n    ],\n    \"trace\": null\n}\n";

const NUMBERS: &[u8] = br#"[0,7,-3,42,1700000012,3.14159,-0.001,1e9,6.02214076E+23,-1.5e-10,2147483647,0.5,100,-20,65535,12345678901234567890]"#;

const STRINGS: &[u8] = br#"["The quick brown fox jumps over the lazy dog","arn:aws:iot:eu-west-1:123456789012:thing/sensor-0042","","x","MIIDdzCCAl+gAwIBAgIEAgAAuTANBgkqhkiG9w0BAQUFADBaMQswCQYDVQQGEwJJ"]"#;

const ESCAPES: &[u8] = br#"["line\none\r\n","C:\\dir\\file","say \"hi\"","\u00e9t\u00E9","\ud83d\ude00\uD834\udd1e","a\/b\tc\b\f"]"#;

const UTF8: &str = "[\"été à la plage\",\"температура\",\"温度センサー\",\"😀🚀𝄞\",\"µ±°C\"]";

const LITERALS: &[u8] = br#"[true,false,null,true,true,false,null,null,{"a":true,"b":false,"c":null}]"#;

/// Thirty-two levels, arrays and objects in turn: the deepest that is legal.
const DEEP: &[u8] = br#"[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":[{"a":1}]}]}]}]}]}]}]}]}]}]}]}]}]}]}]}]"#;

/// Many small closed collections side by side.
const RECORDS: &[u8] = br#"[{"y":1},{"y":2},[],{},[[1],[2]],{"y":3},{"z":[4,5]},{"y":{"w":6}},[7],[8,9]]"#;

/// Refusals: every one of the four statuses, early and late.
const REJECTS: &[&[u8]] = &[
    b"",
    b"   ",
    b"[1,2",
    br#"{"a":1,}"#,
    br#"{"a" 1}"#,
    b"[01]",
    b"[1.]",
    br#"["\ud83d"]"#,
    b"[\"\xc0\xaf\"]",
    b"[\"a\tb\"]",
    b"[1,2}",
    b"tru",
    b"{}x",
    b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[",
];

const HITS: &[&[u8]] = &[
    b"version",
    b"timestamp",
    b"clientToken",
    b"state.desired.led",
    b"state.reported.fw",
    b"state.desired.setpoint",
    b"metadata.desired.fan.timestamp",
];
const MISSES: &[&[u8]] = &[b"error", b"state.delta", b"state.desired.humidity", b"code", b"versions", b"tamp"];
const BAD: &[&[u8]] = &[b".", b"a.", b"a..b", b"[", b"[x]", b"[99999999999999999999]", b"state.", b"state.desired.."];
const LONGKEY: &[u8] = br#"{"telemetryIntervalSeconds":30,"telemetryIntervalMinutes":5,"telemetryIntervalHours":1,"certificateFingerprint":"ab:cd","telemetryInterval":9}"#;
const LONGKEYS: &[&[u8]] = &[b"telemetryIntervalMinutes", b"telemetryInterval", b"certificateFingerprint"];

/// Forty small numbers, then a few of everything.
const ARRAY: &[u8] = br#"[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39]"#;
const ARRAYQ: &[&[u8]] = &[b"[0]", b"[7]", b"[39]", b"[40]", b"[1000000]"];
const RECORDQ: &[&[u8]] = &[b"[0].y", b"[4][1][0]", b"[7].y.w", b"[9][1]", b"[6].z[1]", b"[5].z"];
const PRETTYQ: &[&[u8]] = &[b"network.dns[1]", b"tasks[1].prio", b"trace", b"network.ssid"];
const DEEPQ: &[&[u8]] = &[
    b"[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a[0].a",
    b"[0].a[0].a[0].a[0].b",
];

fn status(v: Validity) -> u64 {
    match v {
        Validity::Valid => 1,
        Validity::Illegal => 2,
        Validity::MaxDepthExceeded => 3,
        Validity::Partial => 4,
        Validity::BadParameter => 5,
    }
}

#[inline(never)]
fn validates(docs: &[&[u8]]) -> u64 {
    let mut h = SEED;
    for _ in 0..REPS {
        for d in docs {
            h = fold(h, status(validate(black_box(d))));
        }
    }
    h
}

#[inline(never)]
fn searches(doc: &[u8], queries: &[&[u8]]) -> u64 {
    let mut h = SEED;
    for _ in 0..REPS {
        for q in queries {
            h = match search(black_box(doc), black_box(q)) {
                Ok(m) => fold(h, (m.offset as u64) << 32 | (m.value.len() as u64) << 8 | m.kind as u64),
                Err(NotFound::Missing) => fold(h, 1),
                Err(NotFound::BadQuery) => fold(h, 2),
            };
        }
    }
    h
}

#[inline(never)]
fn iterates(docs: &[&[u8]]) -> u64 {
    let mut h = SEED;
    for _ in 0..REPS {
        for d in docs {
            let (mut start, mut next) = (0usize, 0usize);
            loop {
                match iterate(black_box(d), &mut start, &mut next) {
                    Ok(p) => {
                        let k = p.key.map_or(0, |k| k.len() as u64 + 1);
                        h = fold(h, (p.offset as u64) << 32 | (p.value.len() as u64) << 8 | p.kind as u64);
                        h = fold(h, (p.key_offset as u64) << 32 | k << 16 | next as u64);
                    }
                    Err(e) => {
                        h = fold(h, match e {
                            Stopped::Exhausted => 1,
                            Stopped::NotACollection => 2,
                            Stopped::BadCursor => 3,
                        });
                        break;
                    }
                }
            }
        }
    }
    h
}

#[riscv_rt::entry]
fn main() -> ! {
    row("v_shadow", || validates(&[SHADOW]));
    row("v_pretty", || validates(&[PRETTY]));
    row("v_numbers", || validates(&[NUMBERS]));
    row("v_strings", || validates(&[STRINGS]));
    row("v_escapes", || validates(&[ESCAPES]));
    row("v_utf8", || validates(&[UTF8.as_bytes()]));
    row("v_literals", || validates(&[LITERALS]));
    row("v_deep", || validates(&[DEEP]));
    row("v_records", || validates(&[RECORDS]));
    row("v_rejects", || validates(REJECTS));
    row("q_hits", || searches(SHADOW, HITS));
    row("q_misses", || searches(SHADOW, MISSES));
    row("q_bad", || searches(SHADOW, BAD));
    row("q_longkey", || searches(LONGKEY, LONGKEYS));
    row("q_array", || searches(ARRAY, ARRAYQ));
    row("q_records", || searches(RECORDS, RECORDQ));
    row("q_pretty", || searches(PRETTY, PRETTYQ));
    row("q_deep", || searches(DEEP, DEEPQ));
    row("i_objects", || iterates(&[SHADOW, LONGKEY, PRETTY]));
    row("i_arrays", || iterates(&[ARRAY, RECORDS, STRINGS, b"[]", b"42", b""]));
    pass()
}

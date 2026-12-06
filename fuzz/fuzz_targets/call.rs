//! The request state machine driven by any sequence of responses and
//! transport failures, on a simulated clock: it always finishes, never
//! after its deadline, never sends two requests closer than the rate
//! limiter's spacing, and leaves no reservation behind.
#![no_main]

use std::time::Duration;

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use musicbrainz_api::__fuzz::{self, Answer, CallPlan};
use musicbrainz_api::transport::{Headers, TransportErrorKind};

#[derive(Debug, Arbitrary)]
struct Input {
    post: bool,
    deadline_s: u16,
    max_attempts: u8,
    seed: u64,
    answers: Vec<Scripted>,
}

#[derive(Debug, Arbitrary)]
enum Scripted {
    Response {
        status: Status,
        headers: Vec<(Header, String)>,
        latency_ms: u32,
    },
    Failure {
        kind: Kind,
        latency_ms: u32,
    },
}

/// Statuses with a meaning of their own, or any other.
#[derive(Debug, Arbitrary)]
enum Status {
    Ok,
    Redirect(u8),
    Unauthorized,
    TooManyRequests,
    BadGateway,
    Unavailable,
    GatewayTimeout,
    Other(u16),
}

impl Status {
    fn code(&self) -> u16 {
        const REDIRECTS: [u16; 5] = [301, 302, 303, 307, 308];
        match self {
            Self::Ok => 200,
            Self::Redirect(i) => REDIRECTS[usize::from(*i) % REDIRECTS.len()],
            Self::Unauthorized => 401,
            Self::TooManyRequests => 429,
            Self::BadGateway => 502,
            Self::Unavailable => 503,
            Self::GatewayTimeout => 504,
            Self::Other(code) => *code,
        }
    }
}

/// Headers the state machine reads.
#[derive(Debug, Arbitrary)]
enum Header {
    RetryAfter,
    Location,
    RateLimitZone,
    RateLimitReason,
    Other,
}

impl Header {
    const fn name(&self) -> &'static str {
        match self {
            Self::RetryAfter => "retry-after",
            Self::Location => "location",
            Self::RateLimitZone => "x-ratelimit-zone",
            Self::RateLimitReason => "x-ratelimit-reason",
            Self::Other => "x-other",
        }
    }
}

#[derive(Debug, Arbitrary)]
enum Kind {
    Connect,
    Timeout,
    Io,
    Tls,
    BodyTooLarge,
    Other,
}

impl Kind {
    const fn kind(&self) -> TransportErrorKind {
        match self {
            Self::Connect => TransportErrorKind::Connect,
            Self::Timeout => TransportErrorKind::Timeout,
            Self::Io => TransportErrorKind::Io,
            Self::Tls => TransportErrorKind::Tls,
            Self::BodyTooLarge => TransportErrorKind::BodyTooLarge { limit: 1024 },
            Self::Other => TransportErrorKind::Other,
        }
    }
}

/// Far more steps than any call within a 10-minute deadline needs.
const MAX_STEPS: usize = 100_000;

fuzz_target!(|input: Input| {
    let plan = CallPlan {
        post: input.post,
        // 1 s to 10 minutes.
        deadline: Duration::from_secs(u64::from(input.deadline_s % 600) + 1),
        max_attempts: u32::from(input.max_attempts % 8),
        seed: input.seed,
    };
    let answers = input
        .answers
        .iter()
        .map(|a| match a {
            Scripted::Response {
                status,
                headers,
                latency_ms,
            } => Answer::Response {
                status: status.code(),
                headers: headers
                    .iter()
                    .map(|(h, v)| (h.name(), v.clone()))
                    .collect::<Headers>(),
                latency: Duration::from_millis(u64::from(*latency_ms)),
            },
            Scripted::Failure { kind, latency_ms } => Answer::Failure {
                kind: kind.kind(),
                latency: Duration::from_millis(u64::from(*latency_ms)),
            },
        })
        .collect();

    let trace = __fuzz::drive_call(&plan, answers, MAX_STEPS)
        .unwrap_or_else(|| panic!("the call did not finish in {MAX_STEPS} steps: {plan:?}"));
    assert!(
        trace.elapsed <= plan.deadline,
        "finished {:?} after a deadline of {:?}",
        trace.elapsed,
        plan.deadline
    );
    for pair in trace.sends.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(
            gap >= trace.base_interval,
            "two requests {gap:?} apart, under the limiter's {:?}",
            trace.base_interval
        );
    }
    assert_eq!(trace.queued_after, 0, "a reservation outlived its call");
});

//! Shared pieces of the opt-in model downloads.
use std::{
    future::Future,
    io,
    pin::pin,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// No overall timeout, because large models take minutes on slow connections; a stalled one still
/// fails after 30 seconds without data.
pub(crate) fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
}

/// Runs `future` until it finishes or `cancel` is set, in which case it is dropped and `None`
/// returned. Works even while the connection is stalled.
pub(crate) async fn unless_cancelled<F: Future>(
    cancel: &AtomicBool,
    future: F,
) -> Option<F::Output> {
    let mut future = pin!(future);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        tokio::select! {
            output = &mut future => return Some(output),
            () = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
    }
}

/// Blocks on `future` from any thread. A separate thread hosts the runtime because blocking on one
/// directly panics when the caller is already inside an async task.
pub(crate) fn run_blocking<T: Send>(future: impl Future<Output = T> + Send) -> io::Result<T> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                Ok(runtime.block_on(future))
            })
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

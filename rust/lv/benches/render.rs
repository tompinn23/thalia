//! Measures what comparing whole renders costs. Run with `cargo bench`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use lv::{Event, Rendered, diff, html, keyed};

/// Counts the bytes currently allocated.
struct CountingAllocator;

static ALLOCATED: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        ALLOCATED.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[derive(Event)]
enum IssueEvent {
    Close { id: usize },
}

#[derive(Clone)]
struct Issue {
    id: usize,
    title: String,
    assignee: String,
    open: bool,
}

fn issues(count: usize) -> Vec<Issue> {
    (0..count)
        .map(|id| Issue {
            id,
            title: format!("Issue number {id} needs attention"),
            assignee: format!("user-{}", id % 20),
            open: id % 3 != 0,
        })
        .collect()
}

fn page(issues: &[Issue]) -> Rendered {
    html! {
        <main id="content">
            <h1>{issues.len()} " issues"</h1>
            <table><tbody id="issues">{keyed(issues, |issue| issue.id, row)}</tbody></table>
        </main>
    }
}

fn row(issue: &Issue) -> Rendered {
    html! {
        <tr id={format!("issue-{}", issue.id)} class={issue.open.then_some("open")}>
            <td>{issue.id}</td>
            <td><a href={format!("/issues/{}", issue.id)}>{&issue.title}</a></td>
            <td>{&issue.assignee}</td>
            <td><button phx-click={IssueEvent::Close { id: issue.id }}>"Close"</button></td>
        </tr>
    }
}

/// Returns the median time of many runs.
fn measure<T>(run: impl Fn() -> T) -> Duration {
    let mut times: Vec<Duration> = (0..301)
        .map(|_| {
            let start = Instant::now();
            black_box(run());
            start.elapsed()
        })
        .collect();
    times.sort();
    times[times.len() / 2]
}

/// Measures comparing and encoding one update, and prints its size.
fn report_update(name: &str, old: &Rendered, new: &Rendered) {
    let encode = || {
        diff::diff(old, new).map_or_else(String::new, |diff| {
            serde_json::to_string(&diff).expect("a diff serializes")
        })
    };
    println!(
        "  {name:<24} {:>10.1?} {:>9} bytes sent",
        measure(encode),
        encode().len()
    );
}

fn report(count: usize) {
    let items = issues(count);
    let before = ALLOCATED.load(Ordering::Relaxed);
    let old = page(&items);
    let retained = ALLOCATED.load(Ordering::Relaxed) - before;

    println!("{count} rows");
    println!(
        "  {:<24} {:>10.1?} {retained:>9} bytes kept per connection",
        "render",
        measure(|| page(&items))
    );
    report_update("diff, no change", &old, &old.clone());

    let mut changed = items.clone();
    changed[count / 2].title = "Changed".to_owned();
    report_update("diff, one row changed", &old, &page(&changed));

    report_update("diff, first row removed", &old, &page(&items[1..]));

    let full = || serde_json::to_string(&diff::full(&old)).expect("a render serializes");
    println!(
        "  {:<24} {:>10.1?} {:>9} bytes sent",
        "full render on join",
        measure(full),
        full().len()
    );
    println!(
        "  {:<24} {:>21} bytes",
        "page as HTML",
        old.to_string().len()
    );
}

fn main() {
    report(10);
    report(1000);
}

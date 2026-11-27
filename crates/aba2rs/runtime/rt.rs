// The part of every compiled Aba program that Aba brings: how values are shown, the
// built-ins, and the natives a host gives. It is built once as a crate, or written
// into a program as a module, so that the program is one file rustc can build.
#[allow(dead_code, unused_imports, clippy::all)]
mod rt {
    use std::fmt::Write as _;

    /// Raw bytes that grow in place.
    #[derive(Clone, PartialEq, Default, Hash)]
    pub struct Bytes(pub Vec<u8>);

    /// `(hash x)`: equal values give the same number. The numbers differ
    /// from one run of a program to the next, as a `HashMap`'s do.
    pub fn hash<T: std::hash::Hash + ?Sized>(value: &T) -> u64 {
        use std::hash::BuildHasher;
        static KEYS: std::sync::OnceLock<std::collections::hash_map::RandomState> =
            std::sync::OnceLock::new();
        KEYS.get_or_init(std::collections::hash_map::RandomState::new)
            .hash_one(value)
    }

    type CallbackSlot = std::thread::LocalKey<std::cell::Cell<*mut std::ffi::c_void>>;

    /// Register a borrowed callback for the extent of the native call.
    pub fn with_c_callback<T>(
        slot: &'static CallbackSlot,
        state: *mut std::ffi::c_void,
        call: impl FnOnce() -> T,
    ) -> T {
        struct Restore<'a> {
            slot: &'a std::cell::Cell<*mut std::ffi::c_void>,
            previous: *mut std::ffi::c_void,
        }

        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.slot.set(self.previous);
            }
        }

        slot.with(|slot| {
            let _restore = Restore { slot, previous: slot.replace(state) };
            call()
        })
    }

    pub fn c_callback_state(
        slot: &'static CallbackSlot,
        context: Option<*mut std::ffi::c_void>,
    ) -> *mut std::ffi::c_void {
        let active = slot.try_with(std::cell::Cell::get).unwrap_or(std::ptr::null_mut());
        if active.is_null() || context.is_some_and(|context| context != active) {
            panic("C invoked an Aba callback outside its same-thread call");
        }
        active
    }

    /// An Aba unwind cannot cross the native frame. C provides no safe
    /// return value for this unexpected failure.
    pub fn run_c_callback<T>(run: impl FnOnce() -> T) -> T {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
            Ok(result) => result,
            Err(_) => {
                eprintln!("panic: Aba callback cannot return safely to C");
                flush();
                std::process::exit(101);
            }
        }
    }

    /// An address a C function gave, kept as the number it is so that it
    /// may go to another thread.
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct Ptr(pub usize);

    /// The items of a collection, one at a time.
    pub type Items<'a, T> = Box<dyn Iterator<Item = T> + 'a>;

    // ---- what a program reports ----
    //
    // Run by itself a program prints what it prints. `ABA_RECORDS=panic` has a panic written
    // as a record on standard error; `ABA_RECORDS=all` has everything written as records on
    // standard output, for a session and the REPL to read.

    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

    const PLAIN: u8 = 0;
    const PANIC_RECORDS: u8 = 1;
    const ALL_RECORDS: u8 = 2;

    static RECORDS: AtomicU8 = AtomicU8::new(PLAIN);
    static MUTED: AtomicBool = AtomicBool::new(false);

    const RECORD_START: char = '\u{1e}';
    const FIELD_GAP: char = '\u{1f}';

    /// The number of the Aba place no code came from.
    pub const NOWHERE: u32 = u32::MAX;

    std::thread_local! {
        /// The Aba place of the code this thread runs, by its number.
        static PLACE: std::cell::Cell<u32> = const { std::cell::Cell::new(NOWHERE) };
        static C_EXPORT_CATCHES_PANIC: std::cell::Cell<bool> = const {
            std::cell::Cell::new(false)
        };
    }

    /// Lets a fallible C export catch an Aba panic without changing the
    /// process-wide panic hook or the handling of panics on other threads.
    pub fn contain_c_export_panic<T>(body: impl FnOnce() -> T) -> Result<T, ()> {
        struct Restore(bool);

        impl Drop for Restore {
            fn drop(&mut self) {
                C_EXPORT_CATCHES_PANIC.with(|active| active.set(self.0));
            }
        }

        let _restore = Restore(C_EXPORT_CATCHES_PANIC.with(|active| active.replace(true)));
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).map_err(|_| ())
    }

    /// Proof that the place of the code running was just noted: what a
    /// built-in that may panic takes last, so its panic says where.
    pub struct Here;

    /// Notes the Aba place of the code about to run.
    pub fn here(place: u32) -> Here {
        PLACE.with(|current| current.set(place));
        Here
    }

    /// Reads how the program was started. The first thing `main` does.
    pub fn start() {
        let mode = match std::env::var("ABA_RECORDS").as_deref() {
            Ok("all") => ALL_RECORDS,
            Ok("panic") => PANIC_RECORDS,
            _ => PLAIN,
        };
        RECORDS.store(mode, Ordering::Relaxed);
    }

    /// Only the part of a stack that is used is ever taken.
    const STACK_BYTES: usize = 1 << 30;
    const SMALLER_STACK_BYTES: usize = 256 << 20;

    /// Runs the program: all of what `main` does. It runs on a thread of
    /// its own, whose stack has room for calls nested deep.
    pub fn run(program: fn()) {
        start();
        // A Rust panic here is a fault in what Aba wrote: it is told as one,
        // and in Rust's own words only on asking.
        let shows_rust = std::env::var_os("ABA_SHOW_RUST").is_some();
        std::panic::set_hook(Box::new(move |info| {
            let help = match shows_rust {
                true => format!("rustc's program says: {info}"),
                false => "this is a fault in Aba, not in the program: please report it".to_string(),
            };
            stop("the program stopped with no panic of its own", "", &help);
        }));
        for stack_bytes in [STACK_BYTES, SMALLER_STACK_BYTES] {
            let started = std::thread::Builder::new()
                .name("main".to_string())
                .stack_size(stack_bytes)
                .spawn(program);
            if let Ok(thread) = started {
                let ended = thread.join();
                flush();
                // A panic that is not one of Aba's has said what it is.
                if ended.is_err() {
                    std::process::exit(101);
                }
                return;
            }
        }
        program();
        flush();
    }

    /// Has what the program prints go nowhere, or go out again. A session
    /// runs the entries before the newest one muted.
    pub fn mute(on: bool) {
        MUTED.store(on, Ordering::Relaxed);
    }

    fn is_muted() -> bool {
        MUTED.load(Ordering::Relaxed)
    }

    fn records_all() -> bool {
        RECORDS.load(Ordering::Relaxed) == ALL_RECORDS
    }

    fn record(kind: char, payload: &str) -> String {
        format!("{RECORD_START}{kind}{}:{payload}", payload.len())
    }

    fn write_record(kind: char, payload: &str) {
        put_out(record(kind, payload).as_bytes());
    }

    std::thread_local! {
        /// The Aba functions this thread is in, the newest last: each
        /// one's number and the place of the call that started it.
        static FRAMES: std::cell::RefCell<Vec<(u32, u32)>> =
            const { std::cell::RefCell::new(Vec::new()) };
        static CALLED_AT: std::cell::Cell<u32> = const { std::cell::Cell::new(NOWHERE) };
    }

    const MOST_CALLS: usize = 10_000;

    /// Notes the place of the call about to start a function.
    pub fn calling(place: u32) {
        CALLED_AT.with(|at| at.set(place));
    }

    /// A fn Aba made without `once`: one that may be called again, as Rust's `FnMut` may.
    /// rustc refuses a fn that gives away what it captured. `Args` is the parameters as a tuple.
    pub trait Again<Args, R> {}

    macro_rules! again {
        ($($a:ident),*) => {
            impl<F: FnMut($($a),*) -> R, R, $($a),*> Again<($($a,)*), R> for F {}
        };
    }
    again!();
    again!(A);
    again!(A, B);
    again!(A, B, C);
    again!(A, B, C, D);
    again!(A, B, C, D, E);
    again!(A, B, C, D, E, G);
    again!(A, B, C, D, E, G, H);
    again!(A, B, C, D, E, G, H, I);
    again!(A, B, C, D, E, G, H, I, J);
    again!(A, B, C, D, E, G, H, I, J, K);
    again!(A, B, C, D, E, G, H, I, J, K, L);
    again!(A, B, C, D, E, G, H, I, J, K, L, M);

    /// A fn made without `once`, as it was: rustc checks it may be called
    /// again. Nothing about the fn changes.
    pub fn again<Args, R, F: Again<Args, R>>(f: F) -> F {
        f
    }

    /// Gives `value` back, after noting the place of the call it is the
    /// last argument of: what an argument calls has run by then.
    pub fn then_calling<T>(value: T, place: u32) -> T {
        calling(place);
        value
    }

    /// That an Aba function is running, until it returns.
    pub struct Frame;

    /// Notes that the Aba function numbered `function` starts.
    pub fn enter(function: u32) -> Frame {
        let place = CALLED_AT.with(std::cell::Cell::get);
        let depth = FRAMES.with(|frames| {
            let mut frames = frames.borrow_mut();
            frames.push((function, place));
            frames.len()
        });
        let frame = Frame;
        if depth > MOST_CALLS {
            PLACE.with(|current| current.set(place));
            stop(
                "recursion deeper than 10,000 calls",
                "",
                "give the recursion an end, or use a loop",
            );
        }
        frame
    }

    impl Drop for Frame {
        fn drop(&mut self) {
            FRAMES.with(|frames| {
                frames.borrow_mut().pop();
            });
        }
    }

    /// Newest first: the function each call was made in and its place, as `function:place`.
    fn calls_here() -> String {
        FRAMES.with(|frames| {
            let frames = frames.borrow();
            let mut calls: Vec<String> = Vec::new();
            for index in (1..frames.len()).rev() {
                let (caller, _) = frames[index - 1];
                let (_, place) = frames[index];
                calls.push(format!("{caller}:{place}"));
            }
            calls.join(",")
        })
    }

    /// Reports a panic at the last noted place. An ordinary program exits.
    /// A fallible C export unwinds only to its Rust boundary.
    pub fn stop(headline: &str, label: &str, help: &str) -> ! {
        flush();
        let place = PLACE.with(std::cell::Cell::get);
        let calls = calls_here();
        let payload = format!(
            "{place}{FIELD_GAP}{headline}{FIELD_GAP}{label}{FIELD_GAP}{help}{FIELD_GAP}{calls}"
        );
        match RECORDS.load(Ordering::Relaxed) {
            ALL_RECORDS => write_record('X', &payload),
            PANIC_RECORDS => eprint!("{}", record('X', &payload)),
            _ => eprintln!("panic: {headline}"),
        }
        flush();
        if C_EXPORT_CATCHES_PANIC.with(std::cell::Cell::get) {
            std::panic::resume_unwind(Box::new(()));
        }
        std::process::exit(101)
    }

    /// Stops the program with a message and no more to say.
    pub fn panic(message: &str) -> ! {
        stop(message, "", "")
    }

    /// `(panic message)`.
    pub fn c_bit_range<T: Copy + Into<i128>>(value: T, minimum: i128, maximum: i128, here: Here) -> T {
        if !(minimum..=maximum).contains(&value.into()) {
            panic_at("C bit-field value is out of range", here);
        }
        value
    }

    pub fn panic_at(message: &str, _here: Here) -> ! {
        stop(message, "", "")
    }

    /// What a name with a contract and nothing given to it yet gives: it stops the program.
    pub fn no_value<T>() -> T {
        stop(
            "this name has no value here",
            "",
            "give it one with defn or def before it is used",
        )
    }

    /// Stops the program at a form Aba cannot write as Rust yet.
    pub fn unbuilt(what: &str) -> ! {
        panic(&format!("aba cannot write {what} as Rust yet"))
    }

    pub fn no_match() -> ! {
        panic("no arm of the match takes this value")
    }

    /// Says that top-level form `number` of the newest entry starts.
    pub fn form(number: usize) {
        if records_all() && !is_muted() {
            write_record('F', &number.to_string());
        }
    }

    /// Shows a top-level form's value by a text that stands for it, as
    /// `<fn>` does for a fn.
    pub fn echo_text(shown: &str, type_name: &str) {
        if records_all() && !is_muted() {
            write_record('V', &format!("{shown}{FIELD_GAP}{type_name}"));
        }
    }

    /// Shows the value of a top-level form, as the REPL does.
    pub fn echo<T: Show + ?Sized>(value: &T, type_name: &str) {
        if records_all() && !is_muted() {
            write_record('V', &format!("{}{FIELD_GAP}{type_name}", repr(value)));
        }
    }

    /// A value to be read through: one lent, or one made where it is
    /// asked for and held here until the reader is done.
    pub enum Lent<'a, T> {
        Borrowed(&'a T),
        Owned(T),
    }

    impl<T> std::ops::Deref for Lent<'_, T> {
        type Target = T;
        fn deref(&self) -> &T {
            match self {
                Lent::Borrowed(value) => value,
                Lent::Owned(value) => value,
            }
        }
    }

    /// Lets a value go where it is: its `drop!` runs here.
    pub fn discard<T>(_value: T) {}

    // ---- showing values ----

    /// How a value is written: `repr` as the REPL shows it, text and
    /// chars in quotes; `show` as `print` writes it.
    pub trait Show {
        fn repr(&self, out: &mut String);
        fn show(&self, out: &mut String) {
            self.repr(out)
        }
    }

    pub fn show<T: Show + ?Sized>(value: &T) -> String {
        let mut out = String::new();
        value.show(&mut out);
        out
    }

    pub fn repr<T: Show + ?Sized>(value: &T) -> String {
        let mut out = String::new();
        value.repr(&mut out);
        out
    }

    macro_rules! show_plain {
        ($($ty:ty),*) => {$(
            impl Show for $ty {
                fn repr(&self, out: &mut String) {
                    let _ = write!(out, "{}", self);
                }
            }
        )*};
    }
    show_plain!(i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, bool);

    impl Show for f64 {
        fn repr(&self, out: &mut String) {
            let _ = write!(out, "{:?}", self);
        }
    }

    impl Show for f32 {
        fn repr(&self, out: &mut String) {
            let _ = write!(out, "{:?}", self);
        }
    }

    impl Show for char {
        fn repr(&self, out: &mut String) {
            let _ = write!(out, "{:?}", self);
        }
        fn show(&self, out: &mut String) {
            out.push(*self);
        }
    }

    impl Show for () {
        fn repr(&self, out: &mut String) {
            out.push_str("nil");
        }
    }

    impl Show for String {
        fn repr(&self, out: &mut String) {
            let _ = write!(out, "{:?}", self.as_str());
        }
        fn show(&self, out: &mut String) {
            out.push_str(self);
        }
    }

    impl Show for str {
        fn repr(&self, out: &mut String) {
            let _ = write!(out, "{:?}", self);
        }
        fn show(&self, out: &mut String) {
            out.push_str(self);
        }
    }

    impl Show for Bytes {
        fn repr(&self, out: &mut String) {
            out.push_str("(Bytes [");
            for (index, byte) in self.0.iter().enumerate() {
                let gap = if index > 0 { " " } else { "" };
                let _ = write!(out, "{gap}{byte}");
            }
            out.push_str("])");
        }
    }

    /// Past this depth `...` stands for the rest, as Aba's own reader nests no deeper.
    const SHOWN_DEPTH: usize = 10_000;

    std::thread_local! {
        static SHOWING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Shows a part of a value, one level deeper than the value.
    pub fn part<T: Show + ?Sized>(value: &T, out: &mut String) {
        let depth = SHOWING.with(std::cell::Cell::get);
        if depth >= SHOWN_DEPTH {
            out.push_str("...");
            return;
        }
        SHOWING.with(|showing| showing.set(depth + 1));
        value.repr(out);
        SHOWING.with(|showing| showing.set(depth));
    }

    fn each<'a, T: Show + 'a>(out: &mut String, items: impl Iterator<Item = &'a T>) {
        for (index, item) in items.enumerate() {
            if index > 0 {
                out.push(' ');
            }
            part(item, out);
        }
    }

    impl<T: Show> Show for Vec<T> {
        fn repr(&self, out: &mut String) {
            out.push('[');
            each(out, self.iter());
            out.push(']');
        }
    }

    impl<T: Show, const N: usize> Show for [T; N] {
        fn repr(&self, out: &mut String) {
            out.push('[');
            each(out, self.iter());
            out.push(']');
        }
    }

    /// An iterator a value holds shows as what it is, not what is left.
    impl<T> Show for Box<dyn Iterator<Item = T> + '_> {
        fn repr(&self, out: &mut String) {
            out.push_str("<items>");
        }
    }

    impl<T: Show> Show for Option<T> {
        fn repr(&self, out: &mut String) {
            match self {
                None => out.push_str("None"),
                Some(value) => {
                    out.push_str("(Some ");
                    part(value, out);
                    out.push(')');
                }
            }
        }
    }

    impl<T: Show, E: Show> Show for Result<T, E> {
        fn repr(&self, out: &mut String) {
            match self {
                Ok(value) => {
                    out.push_str("(Ok ");
                    part(value, out);
                }
                Err(value) => {
                    out.push_str("(Err ");
                    part(value, out);
                }
            }
            out.push(')');
        }
    }

    impl<T: Show + ?Sized> Show for &T {
        fn repr(&self, out: &mut String) {
            (**self).repr(out)
        }
        fn show(&self, out: &mut String) {
            (**self).show(out)
        }
    }

    impl<T: Show + ?Sized> Show for &mut T {
        fn repr(&self, out: &mut String) {
            (**self).repr(out)
        }
        fn show(&self, out: &mut String) {
            (**self).show(out)
        }
    }

    impl<T: Show + ?Sized> Show for Box<T> {
        fn repr(&self, out: &mut String) {
            (**self).repr(out)
        }
        fn show(&self, out: &mut String) {
            (**self).show(out)
        }
    }

    // ---- numbers ----

    pub fn add<N: Number>(a: N, b: N, _here: Here) -> N {
        a.add(b)
    }
    pub fn sub<N: Number>(a: N, b: N, _here: Here) -> N {
        a.sub(b)
    }
    pub fn mul<N: Number>(a: N, b: N, _here: Here) -> N {
        a.mul(b)
    }
    pub fn div<N: Number>(a: N, b: N, _here: Here) -> N {
        a.div(b)
    }
    pub fn rem<N: Number>(a: N, b: N, _here: Here) -> N {
        a.rem(b)
    }

    fn overflow(type_name: &str) -> ! {
        stop(
            &format!("{type_name} overflow"),
            "the result does not fit in its type",
            "use smaller numbers, or f64 for very large ones",
        )
    }

    fn division_by_zero() -> ! {
        stop(
            "division by zero",
            "",
            "check the divisor first: (if (== d 0) ... (/ n d))",
        )
    }

    pub trait Number: Copy {
        fn add(self, other: Self) -> Self;
        fn sub(self, other: Self) -> Self;
        fn mul(self, other: Self) -> Self;
        fn div(self, other: Self) -> Self;
        fn rem(self, other: Self) -> Self;
    }

    macro_rules! whole_number {
        ($ty:ty, $name:literal) => {
            impl Number for $ty {
                fn add(self, other: Self) -> Self {
                    self.checked_add(other)
                        .unwrap_or_else(|| overflow($name))
                }
                fn sub(self, other: Self) -> Self {
                    self.checked_sub(other)
                        .unwrap_or_else(|| overflow($name))
                }
                fn mul(self, other: Self) -> Self {
                    self.checked_mul(other)
                        .unwrap_or_else(|| overflow($name))
                }
                fn div(self, other: Self) -> Self {
                    if other == 0 {
                        division_by_zero();
                    }
                    self.checked_div(other)
                        .unwrap_or_else(|| overflow($name))
                }
                fn rem(self, other: Self) -> Self {
                    if other == 0 {
                        division_by_zero();
                    }
                    self.checked_rem(other)
                        .unwrap_or_else(|| overflow($name))
                }
            }
        };
    }
    whole_number!(i8, "i8");
    whole_number!(i16, "i16");
    whole_number!(i32, "i32");
    whole_number!(i64, "i64");
    whole_number!(i128, "i128");
    whole_number!(isize, "isize");
    whole_number!(u8, "u8");
    whole_number!(u16, "u16");
    whole_number!(u32, "u32");
    whole_number!(u64, "u64");
    whole_number!(u128, "u128");
    whole_number!(usize, "usize");

    macro_rules! float_number {
        ($($ty:ty),*) => {$(
            impl Number for $ty {
                fn add(self, other: Self) -> Self {
                    self + other
                }
                fn sub(self, other: Self) -> Self {
                    self - other
                }
                fn mul(self, other: Self) -> Self {
                    self * other
                }
                fn div(self, other: Self) -> Self {
                    self / other
                }
                fn rem(self, other: Self) -> Self {
                    self % other
                }
            }
        )*};
    }
    float_number!(f32, f64);

    // ---- collections ----

    pub trait Len {
        fn len_(&self) -> usize;
    }
    impl<T> Len for Vec<T> {
        fn len_(&self) -> usize {
            self.len()
        }
    }
    impl<T, const N: usize> Len for [T; N] {
        fn len_(&self) -> usize {
            N
        }
    }
    /// A text's length is its bytes, as Rust's `len` is.
    impl Len for str {
        fn len_(&self) -> usize {
            self.len()
        }
    }
    impl Len for String {
        fn len_(&self) -> usize {
            self.len()
        }
    }
    impl Len for Bytes {
        fn len_(&self) -> usize {
            self.0.len()
        }
    }
    impl<T: Len + ?Sized> Len for &T {
        fn len_(&self) -> usize {
            (**self).len_()
        }
    }
    impl<T: Len + ?Sized> Len for &mut T {
        fn len_(&self) -> usize {
            (**self).len_()
        }
    }

    pub fn len<T: Len + ?Sized>(of: &T) -> usize {
        of.len_()
    }

    pub fn get<T>(items: &[T], index: usize) -> Option<&T> {
        items.get(index)
    }

    pub fn get_mut<T>(items: &mut [T], index: usize) -> Option<&mut T> {
        items.get_mut(index)
    }

    pub fn get_text_byte(text: &str, index: usize) -> Option<u8> {
        text.as_bytes().get(index).copied()
    }

    pub fn get_byte(bytes: &Bytes, index: usize) -> Option<u8> {
        bytes.0.get(index).copied()
    }

    fn out_of_range(index: usize, length: usize) -> ! {
        stop(
            &format!("index {index} is out of range: the len is {length}"),
            "",
            "check the index against (len v) first",
        )
    }

    /// Item `index` itself; panics when there is none.
    pub fn item<T>(items: &[T], index: usize, _here: Here) -> &T {
        let length = items.len();
        get(items, index).unwrap_or_else(|| out_of_range(index, length))
    }

    pub fn item_mut<T>(items: &mut [T], index: usize, _here: Here) -> &mut T {
        let length = items.len();
        get_mut(items, index).unwrap_or_else(|| out_of_range(index, length))
    }

    /// An item borrowed to change, written as a method: Rust then lets
    /// the index read the collection, as in `v[v.len() - 1]`.
    pub trait ItemMut {
        type Item;
        fn aba_item_mut(&mut self, index: usize, here: Here) -> &mut Self::Item;
    }
    impl<T> ItemMut for Vec<T> {
        type Item = T;
        fn aba_item_mut(&mut self, index: usize, here: Here) -> &mut T {
            item_mut(self, index, here)
        }
    }
    impl<T, const N: usize> ItemMut for [T; N] {
        type Item = T;
        fn aba_item_mut(&mut self, index: usize, here: Here) -> &mut T {
            item_mut(self, index, here)
        }
    }

    pub fn swap<T>(items: &mut [T], a: usize, b: usize, _here: Here) {
        let length = items.len();
        let at = |index: usize| match index < length {
            true => index,
            false => out_of_range(index, length),
        };
        items.swap(at(a), at(b));
    }

    /// What `push!` adds to a text: a text or a char.
    pub trait Pushed {
        fn push_onto(self, text: &mut String);
    }
    impl Pushed for String {
        fn push_onto(self, text: &mut String) {
            text.push_str(&self);
        }
    }
    impl Pushed for &str {
        fn push_onto(self, text: &mut String) {
            text.push_str(self);
        }
    }
    impl Pushed for &String {
        fn push_onto(self, text: &mut String) {
            text.push_str(self);
        }
    }
    impl Pushed for char {
        fn push_onto(self, text: &mut String) {
            text.push(self);
        }
    }

    pub fn push_text<P: Pushed>(text: &mut String, more: P) {
        more.push_onto(text);
    }

    // Each iterator is a type with no destructor: Rust ends what such a
    // value borrows at its last use, as it does a `for` loop's.

    pub fn iter<T>(items: &[T]) -> std::slice::Iter<'_, T> {
        items.iter()
    }

    pub fn iter_copied<T: Copy>(items: &[T]) -> std::iter::Copied<std::slice::Iter<'_, T>> {
        items.iter().copied()
    }

    pub fn iter_mut<T>(items: &mut [T]) -> std::slice::IterMut<'_, T> {
        items.iter_mut()
    }

    /// The items of a vector of borrows to change, each as the borrow it
    /// holds, borrowed again.
    pub fn iter_mut_again<'a, 'b, T>(
        items: &'a mut [&'b mut T],
    ) -> std::iter::Map<
        std::slice::IterMut<'a, &'b mut T>,
        fn(&'a mut &'b mut T) -> &'a mut T,
    > {
        fn again<'a, 'b, T>(item: &'a mut &'b mut T) -> &'a mut T {
            item
        }
        items.iter_mut().map(again as fn(&'a mut &'b mut T) -> &'a mut T)
    }

    pub fn iter_chars(text: &str) -> std::str::Chars<'_> {
        text.chars()
    }

    // ---- conversions ----

    fn does_not_fit<T>(shown: String, into: &str) -> Result<T, String> {
        Err(format!("{shown} does not fit in {into}"))
    }

    /// A value as the number type `T`, or why it does not fit, as Rust's
    /// `T::try_from` gives.
    pub trait ConvertTo<T> {
        fn convert_to(self) -> Result<T, String>;
    }

    /// `(T x)`: `x` as the number type `T`.
    pub fn convert<F: ConvertTo<T>, T>(from: F) -> Result<T, String> {
        from.convert_to()
    }

    macro_rules! whole_to_whole {
        ($from:ty => $($to:ty),*) => {$(
            impl ConvertTo<$to> for $from {
                fn convert_to(self) -> Result<$to, String> {
                    <$to>::try_from(self)
                        .or_else(|_| does_not_fit(self.to_string(), stringify!($to)))
                }
            }
        )*};
    }
    macro_rules! whole_from {
        ($($from:ty),*) => {$(
            whole_to_whole!($from => i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);
            impl ConvertTo<f32> for $from {
                fn convert_to(self) -> Result<f32, String> {
                    Ok(self as f32)
                }
            }
            impl ConvertTo<f64> for $from {
                fn convert_to(self) -> Result<f64, String> {
                    Ok(self as f64)
                }
            }
            impl ConvertTo<char> for $from {
                fn convert_to(self) -> Result<char, String> {
                    let code = u32::try_from(self).ok().and_then(char::from_u32);
                    code.ok_or_else(|| "not a char's code point".to_string())
                }
            }
        )*};
    }
    whole_from!(i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);

    // A float fits a whole number type when, its fraction dropped, it is
    // from the type's least up to its most. The bounds are powers of two,
    // which a float holds exactly.
    macro_rules! float_to_whole {
        ($from:ty => $($to:ty),*) => {$(
            impl ConvertTo<$to> for $from {
                fn convert_to(self) -> Result<$to, String> {
                    let whole = self.trunc();
                    let least = <$to>::MIN as $from;
                    let past = <$to>::MAX as $from + 1.0;
                    match self.is_finite() && whole >= least && whole < past {
                        true => Ok(whole as $to),
                        false => does_not_fit(format!("{self:?}"), stringify!($to)),
                    }
                }
            }
        )*};
    }
    macro_rules! float_from {
        ($($from:ty),*) => {$(
            float_to_whole!($from => i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);
            impl ConvertTo<f32> for $from {
                fn convert_to(self) -> Result<f32, String> {
                    Ok(self as f32)
                }
            }
            impl ConvertTo<f64> for $from {
                fn convert_to(self) -> Result<f64, String> {
                    Ok(self as f64)
                }
            }
        )*};
    }
    float_from!(f32, f64);

    pub fn join_chars(letters: &[char]) -> String {
        letters.iter().collect()
    }

    /// How two values of a type with an order compare: -1, 0 or 1. Two
    /// that have no order, as a NaN has with anything, compare as equal.
    pub fn compare<T: PartialOrd>(left: &T, right: &T) -> i8 {
        match left.partial_cmp(right) {
            Some(std::cmp::Ordering::Less) => -1,
            Some(std::cmp::Ordering::Greater) => 1,
            _ => 0,
        }
    }

    /// The count a shift moves by, as a number of bits.
    pub trait ShiftCount: Copy + Show {
        fn bits(self) -> Option<u32>;
    }

    pub trait Shifted: Sized {
        fn shifted_left(self, by: u32) -> Option<Self>;
        fn shifted_right(self, by: u32) -> Option<Self>;
    }

    macro_rules! shifts {
        ($($ty:ty),*) => {$(
            impl ShiftCount for $ty {
                fn bits(self) -> Option<u32> {
                    u32::try_from(self).ok()
                }
            }
            impl Shifted for $ty {
                fn shifted_left(self, by: u32) -> Option<Self> {
                    self.checked_shl(by)
                }
                fn shifted_right(self, by: u32) -> Option<Self> {
                    self.checked_shr(by)
                }
            }
        )*};
    }
    shifts!(i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);

    fn bad_shift<C: ShiftCount>(count: C) -> ! {
        stop(
            &format!("cannot shift by {} bits", show(&count)),
            "",
            "a shift moves fewer bits than the number has: 0 to 63 for an i64",
        )
    }

    pub fn shl<N: Shifted, C: ShiftCount>(number: N, count: C, _here: Here) -> N {
        let shifted = count.bits().and_then(|by| number.shifted_left(by));
        shifted.unwrap_or_else(|| bad_shift(count))
    }

    pub fn shr<N: Shifted, C: ShiftCount>(number: N, count: C, _here: Here) -> N {
        let shifted = count.bits().and_then(|by| number.shifted_right(by));
        shifted.unwrap_or_else(|| bad_shift(count))
    }

    // ---- bytes ----

    pub fn push_byte(bytes: &mut Bytes, value: u8, _here: Here) {
        bytes.0.push(value);
    }

    pub fn pop_byte(bytes: &mut Bytes) -> Option<u8> {
        bytes.0.pop()
    }

    pub fn put_byte(bytes: &mut Bytes, index: usize, value: u8, here: Here) {
        *item_mut(&mut bytes.0, index, here) = value;
    }

    pub fn iter_bytes(bytes: &Bytes) -> std::iter::Copied<std::slice::Iter<'_, u8>> {
        bytes.0.iter().copied()
    }

    /// `(Bytes n)`: that many zero bytes.
    pub fn zero_bytes(size: usize, _here: Here) -> Bytes {
        Bytes(vec![0; size])
    }

    /// `(Bytes text)`: the UTF-8 of a text.
    pub fn text_bytes(text: &str) -> Bytes {
        Bytes(text.as_bytes().to_vec())
    }

    /// `(str bytes)`: the text some bytes are, when they are UTF-8.
    pub fn bytes_text(bytes: &Bytes) -> Result<String, String> {
        match std::str::from_utf8(&bytes.0) {
            Ok(text) => Ok(text.to_string()),
            Err(error) => Err(format!("the bytes are not UTF-8: {error}")),
        }
    }

    // ---- dreads ----
    //
    // A dread runs on a thread of its own, and only one thread of a program runs at a time:
    // whoever resumes a dread waits until it pauses or ends. So a program does the same
    // thing every run.

    use std::collections::VecDeque;
    use std::sync::{Arc, Condvar, Mutex};

    #[derive(Clone, Copy, PartialEq)]
    enum Turn {
        Resumer,
        Dread,
    }

    struct Flags {
        started: bool,
        done: bool,
        running: bool,
        /// Waiting on a channel, to be woken by it.
        blocked: bool,
        /// Waiting on a blocking C call, to be woken when it returns.
        in_call: bool,
        /// In the queue of abaisms ready to run.
        ready: bool,
        /// Which of its waits it is in: a channel that kept it from an
        /// earlier wait does not wake it from this one.
        wait: u64,
        /// Run by the scheduler, with the other abaisms.
        woven: bool,
        /// Let go while paused: its next turn is to drop what it holds.
        dropped: bool,
        body: Option<Box<dyn FnOnce() + Send>>,
    }

    /// Unwinds a paused dread that was let go, so that each value it holds is dropped.
    struct LetGo;

    /// One dread, whatever it gives.
    pub struct Task {
        turn: Mutex<Turn>,
        turned: Condvar,
        flags: Mutex<Flags>,
    }

    std::thread_local! {
        static CURRENT: std::cell::RefCell<Option<Arc<Task>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// How many dreads and abaisms have started and not ended: each holds a thread.
    static THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    const MOST_THREADS: usize = 4096;

    fn current() -> Option<Arc<Task>> {
        CURRENT.with(|current| current.borrow().clone())
    }

    fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        // A thread that panics ends the program, so no lock is ever
        // left by one that died holding it.
        mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    impl Task {
        fn new(body: Box<dyn FnOnce() + Send>, woven: bool) -> Arc<Task> {
            Arc::new(Task {
                turn: Mutex::new(Turn::Resumer),
                turned: Condvar::new(),
                flags: Mutex::new(Flags {
                    started: false,
                    done: false,
                    running: false,
                    blocked: false,
                    in_call: false,
                    ready: false,
                    wait: 0,
                    woven,
                    dropped: false,
                    body: Some(body),
                }),
            })
        }

        /// Hands the turn to `next`, and waits for `mine` to come back.
        fn hand_over(&self, next: Turn, mine: Turn) {
            let mut turn = locked(&self.turn);
            *turn = next;
            self.turned.notify_all();
            while *turn != mine {
                turn = self
                    .turned
                    .wait(turn)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }

        fn is_done(&self) -> bool {
            locked(&self.flags).done
        }
    }

    fn resume_task(task: &Arc<Task>) {
        let body = {
            let mut flags = locked(&task.flags);
            let help = "check (done? f) first, and resume a dread only from outside it";
            if flags.done {
                stop("this dread has finished", "", help);
            }
            if flags.running {
                stop("this dread is already running", "", help);
            }
            flags.running = true;
            match flags.started {
                true => None,
                false => {
                    flags.started = true;
                    flags.body.take()
                }
            }
        };
        if let Some(body) = body {
            let own = Arc::clone(task);
            let help = "let some finish, or take up where one left off, before starting more";
            if THREADS.fetch_add(1, Ordering::Relaxed) >= MOST_THREADS {
                stop("more than 4,096 dreads are part way through", "", help);
            }
            let started = std::thread::Builder::new().spawn(move || {
                CURRENT.with(|current| *current.borrow_mut() = Some(Arc::clone(&own)));
                {
                    let mut turn = locked(&own.turn);
                    while *turn != Turn::Dread {
                        turn = own
                            .turned
                            .wait(turn)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                }
                let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
                if let Err(cause) = ended {
                    // A panic that is not one of Aba's has said what it is.
                    if !cause.is::<LetGo>() {
                        flush();
                        std::process::exit(101);
                    }
                }
                {
                    let mut flags = locked(&own.flags);
                    flags.done = true;
                    flags.running = false;
                }
                THREADS.fetch_sub(1, Ordering::Relaxed);
                let mut turn = locked(&own.turn);
                *turn = Turn::Resumer;
                own.turned.notify_all();
            });
            if started.is_err() {
                stop("the system has no thread left for this dread", "", help);
            }
        }
        task.hand_over(Turn::Dread, Turn::Resumer);
    }

    fn pause_current(task: &Arc<Task>) {
        locked(&task.flags).running = false;
        task.hand_over(Turn::Resumer, Turn::Dread);
        if locked(&task.flags).dropped {
            std::panic::resume_unwind(Box::new(LetGo));
        }
    }

    /// Has a paused dread drop what it holds, when the last name for it goes. One that
    /// never started holds only its fn, which drops with it.
    fn let_go(task: &Arc<Task>) {
        {
            let mut flags = locked(&task.flags);
            if !flags.started || flags.done || flags.running || flags.dropped {
                return;
            }
            flags.dropped = true;
            flags.running = true;
            flags.blocked = false;
        }
        task.hand_over(Turn::Dread, Turn::Resumer);
    }

    /// `(yield)`.
    pub fn yield_now(_here: Here) {
        match current() {
            Some(task) => pause_current(&task),
            None => stop("yield outside a dread", "", "yield inside (dread (fn [] ...))"),
        }
    }

    /// A function that can pause, and be resumed where it left off.
    pub struct Dread<T> {
        task: Arc<Task>,
        result: Arc<Mutex<Option<T>>>,
    }

    impl<T> Show for Dread<T> {
        fn repr(&self, out: &mut String) {
            out.push_str("<dread>");
        }
    }

    impl<T> Drop for Dread<T> {
        fn drop(&mut self) {
            let_go(&self.task);
        }
    }

    /// `(dread f)`.
    pub fn dread<T, F>(function: F) -> Dread<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let result: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
        let kept = Arc::clone(&result);
        let body = Box::new(move || {
            let value = function();
            *locked(&kept) = Some(value);
        });
        Dread {
            task: Task::new(body, false),
            result,
        }
    }

    /// `(resume d)`: `None` while it is paused, and what it gives once it
    /// has finished.
    pub fn resume<T>(dread: &Dread<T>, _here: Here) -> Option<T> {
        resume_task(&dread.task);
        match dread.task.is_done() {
            true => locked(&dread.result).take(),
            false => None,
        }
    }

    /// `(done? d)`.
    pub fn done<T>(dread: &Dread<T>) -> bool {
        dread.task.is_done()
    }

    // ---- abaisms and channels ----

    static READY: Mutex<VecDeque<Arc<Task>>> = Mutex::new(VecDeque::new());

    /// `(weave f)`: starts an abaism, which runs when the code that wove
    /// it waits or has done its own part.
    pub fn weave<T, F>(function: F)
    where
        F: FnOnce() -> T + Send + 'static,
    {
        let body = Box::new(move || {
            function();
        });
        make_ready(&Task::new(body, true));
    }

    fn step() -> bool {
        let Some(task) = locked(&READY).pop_front() else {
            return false;
        };
        locked(&task.flags).ready = false;
        resume_task(&task);
        let again = {
            let flags = locked(&task.flags);
            !flags.done && !flags.blocked
        };
        // One that only yielded goes to the back, so each takes its turn.
        if again {
            make_ready(&task);
        }
        true
    }

    fn make_ready(task: &Arc<Task>) {
        {
            let mut flags = locked(&task.flags);
            if flags.ready || flags.done {
                return;
            }
            flags.ready = true;
        }
        locked(&READY).push_back(Arc::clone(task));
        settle();
    }

    /// How many blocking C calls are running on threads of their own.
    static IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// Told whenever a blocking call ends or an abaism becomes ready, so
    /// code that cannot pause, waiting for either, goes on.
    static SETTLED: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

    fn settle() {
        *locked(&SETTLED.0) += 1;
        SETTLED.1.notify_all();
    }

    fn wait_settled(done: &dyn Fn() -> bool) {
        let mut seen = locked(&SETTLED.0);
        loop {
            let ready = !locked(&READY).is_empty();
            if done() || ready || IN_FLIGHT.load(Ordering::SeqCst) == 0 {
                return;
            }
            seen = SETTLED
                .1
                .wait(seen)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Runs the test the program was started with, by its Aba name, as `aba test` asks.
    /// Started with no name, the program says each test's name on a line of its own.
    pub fn run_tests(tests: &[(&str, fn())]) {
        let Some(wanted) = std::env::args().nth(1) else {
            for (name, _) in tests {
                println(name);
            }
            return;
        };
        match tests.iter().find(|(name, _)| *name == wanted) {
            Some((_, test)) => {
                test();
                run_ready();
            }
            None => stop(
                &format!("no test is named `{wanted}`"),
                "",
                "aba test runs each function the file marks @test",
            ),
        }
    }

    /// Runs abaisms until none is ready: they have ended, or wait for
    /// something later code may do.
    pub fn run_ready() {
        while step() {}
    }

    /// Who waits on a channel: an abaism or a dread, or code that cannot
    /// pause, which waits by running the abaisms.
    pub enum Waiter {
        /// The dread, and which of its waits this is.
        Task(Arc<Task>, u64),
        Unpaused,
    }

    struct ChanState<T> {
        room: usize,
        buffer: VecDeque<T>,
        senders: VecDeque<Waiter>,
        takers: VecDeque<Waiter>,
        closed: bool,
    }

    /// A channel abaisms send values over. It moves as an `Arc` does:
    /// `(clone ch)` gives a second handle to the same channel.
    pub struct Chan<T> {
        state: Arc<Mutex<ChanState<T>>>,
    }

    impl<T> Clone for Chan<T> {
        fn clone(&self) -> Self {
            Chan {
                state: Arc::clone(&self.state),
            }
        }
    }

    impl<T> Show for Chan<T> {
        fn repr(&self, out: &mut String) {
            out.push_str("<chan>");
        }
    }

    /// `(chan)` and `(chan n)`.
    pub fn chan<T>(room: usize, _here: Here) -> Chan<T> {
        Chan {
            state: Arc::new(Mutex::new(ChanState {
                room,
                buffer: VecDeque::new(),
                senders: VecDeque::new(),
                takers: VecDeque::new(),
                closed: false,
            })),
        }
    }

    fn still_waits(waiter: &Waiter) -> bool {
        match waiter {
            Waiter::Task(task, wait) => {
                let flags = locked(&task.flags);
                flags.blocked && flags.wait == *wait
            }
            Waiter::Unpaused => true,
        }
    }

    /// Whether anyone in a queue still waits, after dropping from its
    /// front those that have stopped.
    fn anyone(queue: &mut VecDeque<Waiter>) -> bool {
        while queue.front().is_some_and(|waiter| !still_waits(waiter)) {
            queue.pop_front();
        }
        !queue.is_empty()
    }

    fn wake(waiter: Waiter) {
        let Waiter::Task(task, _) = waiter else {
            return;
        };
        let woven = {
            let mut flags = locked(&task.flags);
            flags.blocked = false;
            flags.woven
        };
        if woven {
            make_ready(&task);
        }
    }

    fn wake_one(queue: &mut VecDeque<Waiter>) {
        while let Some(waiter) = queue.pop_front() {
            if still_waits(&waiter) {
                wake(waiter);
                return;
            }
        }
    }

    enum Tried<T> {
        Went(T),
        Wait,
        Closed,
    }

    /// A channel, whatever it carries, as something to wait on.
    pub trait Waits {
        /// Puts a waiter in the queue of senders or of takers. A new
        /// taker lets a sender that waits for one hand its value over.
        fn queue(&self, sending: bool, waiter: Waiter);
        /// Takes one waiter that cannot pause out of a queue.
        fn leave(&self, sending: bool);
    }

    impl<T> Waits for Chan<T> {
        fn queue(&self, sending: bool, waiter: Waiter) {
            let mut state = locked(&self.state);
            match sending {
                true => state.senders.push_back(waiter),
                false => {
                    state.takers.push_back(waiter);
                    wake_one(&mut state.senders);
                }
            }
        }

        fn leave(&self, sending: bool) {
            let mut state = locked(&self.state);
            let queue = match sending {
                true => &mut state.senders,
                false => &mut state.takers,
            };
            let mine = queue
                .iter()
                .position(|waiter| matches!(waiter, Waiter::Unpaused));
            if let Some(mine) = mine {
                queue.remove(mine);
            }
        }
    }

    /// One channel to wait on, and whether the wait is to send.
    pub struct Wait<'a> {
        pub channel: &'a dyn Waits,
        pub sending: bool,
    }

    /// Waits until a send or a take on one of the channels may go on.
    /// Whoever waited tries again after.
    pub fn wait_any(on: &[Wait<'_>], _here: Here) {
        match current() {
            // Code a dread runs pauses, to be woken by a channel.
            Some(task) => {
                let wait = {
                    let mut flags = locked(&task.flags);
                    flags.blocked = true;
                    flags.wait += 1;
                    flags.wait
                };
                for one in on {
                    one.channel
                        .queue(one.sending, Waiter::Task(Arc::clone(&task), wait));
                }
                pause_current(&task);
            }
            // Code that cannot pause runs the abaisms instead.
            None => {
                for one in on {
                    one.channel.queue(one.sending, Waiter::Unpaused);
                }
                let mut stepped = step();
                // A blocking call that ends may make an abaism ready.
                if !stepped && IN_FLIGHT.load(Ordering::SeqCst) > 0 {
                    wait_settled(&|| false);
                    stepped = true;
                }
                for one in on {
                    one.channel.leave(one.sending);
                }
                if !stepped {
                    stop(
                        "deadlock: this waits on a channel, and every abaism is waiting too",
                        "",
                        "send to or take from this channel in an abaism, or give it room: (chan 1)",
                    );
                }
            }
        }
    }

    fn wait_on<T>(channel: &Chan<T>, sending: bool) {
        wait_any(&[Wait { channel, sending }], Here);
    }

    /// How a try at a take went.
    pub enum Polled<T> {
        Went(T),
        Wait,
        Closed,
    }

    /// Takes the next value of a channel if there is one, without
    /// waiting: what a `select` case tries.
    pub fn poll_take<T>(channel: &Chan<T>) -> Polled<T> {
        match try_take(channel) {
            Tried::Went(value) => Polled::Went(value),
            Tried::Wait => Polled::Wait,
            Tried::Closed => Polled::Closed,
        }
    }

    /// Sends the value held in `value` if the channel has room or a
    /// taker, without waiting, and says whether it went.
    pub fn poll_send<T>(channel: &Chan<T>, value: &mut Option<T>, _here: Here) -> bool {
        let Some(held) = value.take() else {
            return false;
        };
        match try_send(channel, held) {
            Ok(()) => true,
            Err(back) => {
                *value = Some(back);
                false
            }
        }
    }

    /// Stops a `select` with no default whose every channel is closed:
    /// none of its cases can ever go on.
    pub fn select_closed(_here: Here) -> ! {
        stop(
            "every channel in this select is closed",
            "",
            "add a _ case for when nothing is ready",
        )
    }

    fn try_send<T>(channel: &Chan<T>, value: T) -> Result<(), T> {
        let mut state = locked(&channel.state);
        if state.closed {
            drop(state);
            stop(
                "this channel is closed",
                "",
                "close a channel once nothing will send on it",
            );
        }
        let fits = state.buffer.len() < state.room || anyone(&mut state.takers);
        if !fits {
            return Err(value);
        }
        state.buffer.push_back(value);
        wake_one(&mut state.takers);
        Ok(())
    }

    /// `(send! ch x)`.
    pub fn send<T>(channel: &Chan<T>, value: T, _here: Here) {
        let mut value = value;
        loop {
            match try_send(channel, value) {
                Ok(()) => return,
                Err(back) => value = back,
            }
            wait_on(channel, true);
        }
    }

    fn try_take<T>(channel: &Chan<T>) -> Tried<T> {
        let mut state = locked(&channel.state);
        match state.buffer.pop_front() {
            Some(value) => {
                wake_one(&mut state.senders);
                Tried::Went(value)
            }
            None if state.closed => Tried::Closed,
            None => Tried::Wait,
        }
    }

    /// `(take! ch)`.
    pub fn take<T>(channel: &Chan<T>, _here: Here) -> T {
        loop {
            match try_take(channel) {
                Tried::Went(value) => return value,
                Tried::Closed => stop(
                    "this channel is closed, and has nothing left",
                    "",
                    "use (each [x ch] ...) to take until it closes",
                ),
                Tried::Wait => wait_on(channel, false),
            }
        }
    }

    /// `(next! ch)`: the next value, or `None` once the channel is
    /// closed and empty.
    pub fn take_next<T>(channel: &Chan<T>, _here: Here) -> Option<T> {
        loop {
            match try_take(channel) {
                Tried::Went(value) => return Some(value),
                Tried::Closed => return None,
                Tried::Wait => wait_on(channel, false),
            }
        }
    }

    /// `(close! ch)`: no more sends, and everyone waiting tries again.
    pub fn close<T>(channel: &Chan<T>, _here: Here) {
        let waiters: Vec<Waiter> = {
            let mut state = locked(&channel.state);
            if state.closed {
                drop(state);
                stop(
                    "this channel is already closed",
                    "",
                    "close a channel once, from the side that sends",
                );
            }
            state.closed = true;
            let mut waiters: Vec<Waiter> = state.takers.drain(..).collect();
            waiters.extend(state.senders.drain(..));
            waiters
        };
        for waiter in waiters {
            if still_waits(&waiter) {
                wake(waiter);
            }
        }
    }

    /// The values a channel gives until it is closed and empty, taken
    /// through a borrow of it, as Rust's `Receiver::iter` takes them.
    pub struct ChanItems<'a, T> {
        channel: &'a Chan<T>,
    }

    impl<T> Iterator for ChanItems<'_, T> {
        type Item = T;
        fn next(&mut self) -> Option<T> {
            take_next(self.channel, Here)
        }
    }

    pub fn iter_chan<T>(channel: &Chan<T>) -> ChanItems<'_, T> {
        ChanItems { channel }
    }

    // ---- Rust crates ----

    /// A value a Rust function gave, as Aba's type `A`.
    pub trait IntoAba<A> {
        fn into_aba(self) -> A;
    }

    macro_rules! number_into_aba {
        ($($ty:ty),*) => {$(
            impl IntoAba<$ty> for $ty {
                fn into_aba(self) -> $ty {
                    self
                }
            }
        )*};
    }
    number_into_aba!(i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64);
    impl IntoAba<bool> for bool {
        fn into_aba(self) -> bool {
            self
        }
    }
    impl IntoAba<char> for char {
        fn into_aba(self) -> char {
            self
        }
    }
    impl IntoAba<String> for String {
        fn into_aba(self) -> String {
            self
        }
    }
    impl IntoAba<String> for &str {
        fn into_aba(self) -> String {
            self.to_string()
        }
    }
    impl<A, R: IntoAba<A>> IntoAba<Option<A>> for Option<R> {
        fn into_aba(self) -> Option<A> {
            self.map(IntoAba::into_aba)
        }
    }
    impl<A, R: IntoAba<A>> IntoAba<Vec<A>> for Vec<R> {
        fn into_aba(self) -> Vec<A> {
            self.into_iter().map(IntoAba::into_aba).collect()
        }
    }
    impl<A, R: IntoAba<A>, E: std::fmt::Display> IntoAba<Result<A, String>> for Result<R, E> {
        fn into_aba(self) -> Result<A, String> {
            self.map(IntoAba::into_aba).map_err(|error| error.to_string())
        }
    }

    // ---- C ----

    impl Show for Ptr {
        fn repr(&self, out: &mut String) {
            let _ = write!(out, "<ptr {:#x}>", self.0);
        }
    }

    /// The char C gave as a number.
    pub fn c_char_of(code: u32) -> char {
        char::from_u32(code)
            .unwrap_or_else(|| stop(&format!("C gave {code}, not a char"), "", ""))
    }

    /// A text C gave, copied, so C keeps its own.
    pub fn c_text(pointer: *const std::ffi::c_char) -> String {
        if pointer.is_null() {
            stop("C gave no text: a null str", "", "");
        }
        // SAFETY: the contract says the function gives a NUL-ended text.
        let text = unsafe { std::ffi::CStr::from_ptr(pointer) };
        text.to_string_lossy().into_owned()
    }

    /// A text as C takes it: ended by a NUL, which it cannot hold.
    pub fn c_string(text: &str) -> std::ffi::CString {
        std::ffi::CString::new(text)
            .unwrap_or_else(|_| stop("a str passed to C cannot hold a NUL char", "", ""))
    }

    /// A copy of bytes C reads, so that C cannot change them.
    pub fn c_bytes_copy(bytes: &Bytes) -> Vec<u8> {
        bytes.0.clone()
    }

    /// Where the first of `bytes` is: null for none, as C takes them.
    pub fn c_bytes_ptr(bytes: &[u8]) -> *const u8 {
        match bytes.is_empty() {
            true => std::ptr::null(),
            false => bytes.as_ptr(),
        }
    }

    /// Where the first of `bytes` is, for C to change them in place.
    pub fn c_bytes_mut(bytes: &mut Bytes) -> *mut u8 {
        match bytes.0.is_empty() {
            true => std::ptr::null_mut(),
            false => bytes.0.as_mut_ptr(),
        }
    }

    std::thread_local! {
        /// C's `errno` as the last C call on this thread left it.
        static ERRNO: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    }

    fn errno_now() -> i32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }

    /// Keeps C's `errno` as the call that just returned left it.
    pub fn note_errno() {
        ERRNO.with(|kept| kept.set(errno_now()));
    }

    /// `(errno)`.
    pub fn errno() -> i32 {
        ERRNO.with(std::cell::Cell::get)
    }

    /// A value that goes to another thread although Rust cannot see that it may: a blocking
    /// C call and what it gives, which the thread that made the call waits for.
    pub struct Unshared<T>(pub T);
    // SAFETY: the thread that gives one waits until the other is done.
    unsafe impl<T> Send for Unshared<T> {}

    impl<R, F: FnOnce() -> R> Unshared<F> {
        fn call(self) -> R {
            (self.0)()
        }
    }

    /// Used when `ABA_THREADS` does not say: a whole number from 1 up.
    const DEFAULT_CALLS: usize = 64;

    static CALLS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

    fn most_calls() -> usize {
        static MOST: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        *MOST.get_or_init(|| {
            std::env::var("ABA_THREADS")
                .ok()
                .and_then(|value| value.trim().parse::<usize>().ok())
                .filter(|most| *most >= 1)
                .unwrap_or(DEFAULT_CALLS)
        })
    }

    fn take_call_room() {
        let mut running = locked(&CALLS.0);
        while *running >= most_calls() {
            running = CALLS
                .1
                .wait(running)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *running += 1;
    }

    fn give_call_room() {
        *locked(&CALLS.0) -= 1;
        CALLS.1.notify_one();
    }

    /// Runs a C call marked `:blocking` on a thread of its own. An abaism or a dread that
    /// makes it pauses until it returns. With no thread to be had, the call runs here.
    pub fn blocking<R, F: FnOnce() -> R>(call: Unshared<F>) -> R {
        take_call_room();
        let finished = Arc::new(AtomicBool::new(false));
        let task = current();
        let job = Mutex::new(Some(call));
        let run_job = || {
            let call = locked(&job).take().expect("the call runs once");
            let result = Unshared(call.call());
            (result, errno_now())
        };
        IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        let (result, errno) = std::thread::scope(|scope| {
            let flag = Arc::clone(&finished);
            let waiter = task.clone();
            let started = std::thread::Builder::new().spawn_scoped(scope, move || {
                let ended = run_job();
                // Room is given back as the call returns: the caller may be
                // a paused abaism that waits on others to run first.
                give_call_room();
                let woken = match &waiter {
                    Some(task) => {
                        let mut flags = locked(&task.flags);
                        flag.store(true, Ordering::SeqCst);
                        let woken = flags.in_call;
                        flags.in_call = false;
                        flags.blocked = flags.blocked && !woken;
                        woken && flags.woven
                    }
                    None => {
                        flag.store(true, Ordering::SeqCst);
                        false
                    }
                };
                IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
                if let Some(task) = waiter.filter(|_| woken) {
                    make_ready(&task);
                }
                settle();
                ended
            });
            let thread = match started {
                Ok(thread) => thread,
                Err(_) => {
                    IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
                    let ended = run_job();
                    give_call_room();
                    return ended;
                }
            };
            match &task {
                Some(task) => loop {
                    {
                        let mut flags = locked(&task.flags);
                        if finished.load(Ordering::SeqCst) {
                            break;
                        }
                        flags.blocked = true;
                        flags.in_call = true;
                    }
                    pause_current(task);
                },
                None => {
                    while !finished.load(Ordering::SeqCst) {
                        if !step() {
                            wait_settled(&|| finished.load(Ordering::SeqCst));
                        }
                    }
                }
            }
            match thread.join() {
                Ok(ended) => ended,
                Err(_) => {
                    flush();
                    std::process::exit(101);
                }
            }
        });
        ERRNO.with(|kept| kept.set(errno));
        result.0
    }

    // ---- the natives of aba/io ----

    /// Printed and not yet written out: many lines at once is far quicker than one at a time.
    static OUT: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

    const OUT_HELD: usize = 1 << 13;

    fn out_is_terminal() -> bool {
        static TERMINAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *TERMINAL.get_or_init(|| std::io::IsTerminal::is_terminal(&std::io::stdout()))
    }

    fn put_out(bytes: &[u8]) {
        let mut out = OUT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        out.extend_from_slice(bytes);
        let line_done = out_is_terminal() && bytes.contains(&b'\n');
        if out.len() >= OUT_HELD || line_done {
            write_held(&mut out);
        }
    }

    fn write_held(out: &mut Vec<u8>) {
        use std::io::Write;
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(out);
        let _ = stdout.flush();
        out.clear();
    }

    /// Writes out what the program printed, as before it reads, calls C,
    /// or ends.
    pub fn flush() {
        let mut out = OUT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        write_held(&mut out);
    }

    fn write_out(kind: char, text: &str) {
        if is_muted() {
            return;
        }
        match (records_all(), kind) {
            (true, _) => write_record(kind, text),
            (false, 'E') => {
                flush();
                eprint!("{text}");
            }
            (false, _) => put_out(text.as_bytes()),
        }
    }

    pub fn print(text: &str) {
        write_out('P', text);
    }

    pub fn println(text: &str) {
        write_out('P', &format!("{text}\n"));
    }

    pub fn eprint(text: &str) {
        write_out('E', text);
    }

    pub fn eprintln(text: &str) {
        write_out('E', &format!("{text}\n"));
    }

    pub fn read_line() -> Option<String> {
        flush();
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => {
                if line.ends_with('\n') {
                    line.pop();
                    if line.ends_with('\r') {
                        line.pop();
                    }
                }
                Some(line)
            }
        }
    }

    static SOURCE_LOCK: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();

    pub fn enable_source_lock() {
        if let (Some(resolved), Some(saved)) = (
            std::env::var_os("ABA_RESOLVED_LOCK"),
            std::env::var_os("ABA_SOURCE_LOCK"),
        ) {
            let _ = SOURCE_LOCK.set((resolved.into(), saved.into()));
        }
    }

    pub fn gen_lock(enabled: bool) -> bool {
        if !enabled {
            return false;
        }
        let Some((resolved, saved)) = SOURCE_LOCK.get() else {
            eprintln("Aba: the source build's lockfile is unavailable");
            return false;
        };
        if let Err(error) = super::aba_lockfile::copy_lock(resolved, saved) {
            eprintln(&format!("Aba: cannot save the lockfile: {error}"));
            return false;
        }
        true
    }

    pub fn own_text(text: &str) -> String {
        text.to_owned()
    }

    pub fn text_view(text: &String) -> &str {
        text.as_str()
    }

    pub fn append_text(text: &mut String, suffix: &str) {
        text.push_str(suffix);
    }

    pub fn split_text(text: &str, separator: &str) -> Vec<String> {
        text.split(separator).map(str::to_owned).collect()
    }

    pub fn read_text(path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|error| error.to_string())
    }

    pub fn read_to_string() -> String {
        use std::io::Read;
        flush();
        let mut text = String::new();
        let _ = std::io::stdin().read_to_string(&mut text);
        text
    }

    /// Rust's `env::args`: the program's name, then its arguments. `aba` names
    /// the program by its file, through `ABA_PROGRAM` where it cannot set the first.
    pub fn args() -> Vec<String> {
        let mut args: Vec<String> = std::env::args().collect();
        if let (Ok(name), Some(first)) = (std::env::var("ABA_PROGRAM"), args.first_mut()) {
            *first = name;
        }
        args
    }
}

// Always compile decoders and renderers so disabled providers' projects still open.
type NativeEditor = (&'static str, &'static str, fn(&mut Gallery, &mut Window, &mut Context<Gallery>));

// A menu may have been built before the user disabled the provider.
macro_rules! native_command {
    ($id:literal, $label:literal, $run:path) => {
        ($id, $label, |view, window, cx| {
            if view.packages.enabled($id) {
                $run(view, window, cx);
            }
        })
    };
}

include!(concat!(env!("OUT_DIR"), "/native.rs"));

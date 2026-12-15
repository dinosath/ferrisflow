# ferrisflow-mobile

The Rust half of Ferrisflow on iOS. It builds as a static library that a native
Swift shell links.

GPUI Kit's phone support is **experimental** and iOS-only today; there is no Android
backend yet. The shell follows
[GPUI Kit's mobile guide](https://gpui-kit.com/docs/mobile): the host creates the
GPUI application through `gpui-mobile`, registers an app callback, and calls
`ferrisflow_mobile::mount(documents_dir, cx)` from it.

What works without any of that: the whole data layer. `mount` opens the SQLite
store in the app's Documents folder, so workflows, executions and AI providers
work offline exactly as on desktop.

Not done yet: the Swift host and the `gpui-mobile` platform dependency. It pins a
different GPUI patch release than `gpui-kit` 1.0, so it needs aligning before the
two can share one build.

# The Rust JNI bridge only calls public methods on the plugin class; keep them when minifying.
-keep class dev.poreader.plugin.PoreaderPlugin { *; }
-keep class dev.poreader.plugin.PoreaderNative { *; }


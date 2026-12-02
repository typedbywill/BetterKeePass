# UniFFI / JNA (bindings gerados para bkp-ffi)
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-dontwarn java.awt.*

# Hilt / serviços do sistema referenciados pelo manifesto
-keep class app.betterkeepass.autofill.** { *; }
-keep class app.betterkeepass.passkey.** { *; }

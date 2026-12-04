# R8 (Release): Code schrumpfen, ohne Laufzeit-Reflexion zu brechen.

# Drop-Kern über UniFFI: die Kotlin-Anbindung ruft die Rust-Bibliothek über JNA auf (Reflexion,
# Strukturen und Rückrufe werden zur Laufzeit gesucht).
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-dontwarn java.awt.**
-dontwarn com.sun.jna.**

# Eigene Klassen: React-Native-Module, Dienste, Empfänger und JNI (Texterkennung) – klein, daher
# vollständig behalten statt einzeln aufzuzählen.
-keep class de.snap.drop.** { *; }
-keepclasseswithmembernames class * { native <methods>; }

# Hermes/React Native bringen eigene Regeln mit (consumer rules); Warnungen aus optionalen
# Abhängigkeiten nicht als Fehler werten.
-dontwarn com.facebook.**

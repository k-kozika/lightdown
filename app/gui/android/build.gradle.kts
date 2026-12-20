plugins {
    id("com.android.application") version "9.1.0"
}

android {
    namespace = "jp.kozika.lightdown"
    compileSdk = 36
    defaultConfig {
        applicationId = "jp.kozika.lightdown"
        minSdk = 28
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
    }
    sourceSets["main"].jniLibs.directories.add("build/rust")
}

val sdk = androidComponents.sdkComponents.sdkDirectory
val abi = providers.gradleProperty("abi").orElse("arm64-v8a")
val rust by tasks.registering(Exec::class) {
    workingDir("..")
    // Slint compiles a Java helper against the compile SDK, not the NDK minimum API.
    environment("ANDROID_JAR", sdk.get().file("platforms/android-36/android.jar").asFile)
    commandLine("cargo", "ndk", "-t", abi.get(), "-P", "28", "-o", "android/build/rust",
        "build", "--locked", "--lib", "--release")
}
tasks.named("preBuild") { dependsOn(rust) }

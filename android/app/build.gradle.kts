import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

android {
    namespace = "io.github.janoschbl.amboso"
    compileSdk {
        version = release(37) { minorApiLevel = 1 }
    }
    ndkVersion = "27.1.12297006"

    defaultConfig {
        applicationId = "io.github.janoschbl.amboso"
        minSdk = 28
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
    }

    // A file with storeFile, storePassword and keyAlias. Phones only take updates with the same key.
    val key = providers.environmentVariable("AMBOSO_ANDROID_KEY")
    if (key.isPresent) signingConfigs.create("published") {
        val saved = Properties().apply { File(key.get()).inputStream().use { load(it) } }
        storeFile = File(saved.getProperty("storeFile"))
        storePassword = saved.getProperty("storePassword")
        keyAlias = saved.getProperty("keyAlias")
        keyPassword = saved.getProperty("storePassword")
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // A build on your own machine has the key of that machine, a published one its own.
            signingConfig = signingConfigs.getByName(if (key.isPresent) "published" else "debug")
        }
    }

    // The fonts of the desktop app, from where they already are.
    sourceSets["main"].assets.directories.add("../../assets/fonts")
}

/** Rust for one kind of processor. `-Pabi=x86_64` builds for the emulator instead of a phone. */
val abis = (providers.gradleProperty("abi").orNull ?: "arm64-v8a").split(",")
val sdk = providers.environmentVariable("ANDROID_HOME")
abis.forEach { abi ->
    val target = if (abi == "arm64-v8a") "aarch64-linux-android" else "x86_64-linux-android"
    val task = tasks.register<Exec>("rust-$abi") {
        val root = rootDir.parentFile
        val tools = sdk.map { "$it/ndk/27.1.12297006/toolchains/llvm/prebuilt/linux-x86_64/bin" }.get()
        val name = target.uppercase().replace('-', '_')
        inputs.files(fileTree("$root/crates") { include("**/*.rs", "**/Cargo.toml") }, "$root/Cargo.lock")
        val out = "$projectDir/src/main/jniLibs/$abi/libamboso_mobile.so"
        outputs.file(out)
        workingDir(root)
        environment("CARGO_TARGET_${name}_LINKER", "$tools/${target}28-clang")
        environment("CC_${target.replace('-', '_')}", "$tools/${target}28-clang")
        environment("AR_${target.replace('-', '_')}", "$tools/llvm-ar")
        // Phones with 16 KB memory pages load nothing else.
        environment("CARGO_TARGET_${name}_RUSTFLAGS", "-Clink-arg=-Wl,-z,max-page-size=16384")
        val jobs = System.getenv("JOBS") ?: "6"
        commandLine(
            "sh", "-c",
            "cargo build --locked -j $jobs -p amboso-mobile --lib --profile mobile --target $target --target-dir target/phone && " +
                "mkdir -p '${File(out).parent}' && cp target/phone/$target/mobile/libamboso_mobile.so '$out'",
        )
    }
    tasks.named("preBuild") { dependsOn(task) }
}
android.defaultConfig.ndk.abiFilters.addAll(abis)

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("androidx.core:core-splashscreen:1.2.0")
    implementation("androidx.browser:browser:1.10.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.work:work-runtime-ktx:2.12.0")
    implementation("androidx.profileinstaller:profileinstaller:1.4.1")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
}

kotlin {
    compilerOptions {
        optIn.addAll(
            "androidx.compose.material3.ExperimentalMaterial3Api",
            "androidx.compose.foundation.ExperimentalFoundationApi",
        )
    }
}

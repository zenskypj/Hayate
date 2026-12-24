plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "jp.kaze.browser"
    compileSdk = 36
    ndkVersion = "27.3.13750724"
    sourceSets["main"].jniLibs.srcDir(layout.buildDirectory.dir("rust"))

    defaultConfig {
        applicationId = "jp.kaze.browser"
        minSdk = 26
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
        testInstrumentationRunner = "jp.kaze.browser.ui.EngineSmoke"
        targetSdk = 36
        versionCode = 16
        versionName = "0.5.0-mobile.4"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        buildConfig = true
        compose = true
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
    val compose = "1.7.6"
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.webkit:webkit:1.12.1")
    implementation("androidx.compose.ui:ui:$compose")
    implementation("androidx.compose.foundation:foundation:$compose")
    implementation("androidx.compose.material3:material3:1.3.1")
    implementation("androidx.compose.material:material-icons-core:$compose")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
}
val buildEngine by tasks.registering(Exec::class) {
    workingDir(rootDir)
    commandLine("bash", "build-engine.sh", android.sdkDirectory.absolutePath)
}
tasks.named("preBuild") { dependsOn(buildEngine) }

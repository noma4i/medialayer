// Diagnostic GIF clock bench: replaces kotlin/ui/build.gradle.kts in a temporary checkout only, never in the product tree.
import java.util.Properties

plugins {
  id("com.android.application")
  id("org.jetbrains.kotlin.plugin.compose") version "2.4.21"
}

android {
  namespace = "com.noma4i.medialayer.gifclock.bench"
  compileSdk = 37

  System.getenv("ANDROID_NDK_HOME")?.takeIf { it.isNotBlank() }?.let { home ->
    ndkPath = home
    ndkVersion = Properties().apply { file("$home/source.properties").inputStream().use { load(it) } }.getProperty("Pkg.Revision")
  }

  externalNativeBuild {
    ndkBuild {
      path = file("src/main/jni/Android.mk")
      buildStagingDirectory = file("../build/ui-cxx")
    }
  }

  defaultConfig {
    applicationId = "com.noma4i.medialayer.gifclock.bench"
    minSdk = 33
    targetSdk = 37
    ndk {
      abiFilters += "arm64-v8a"
    }
  }

  buildTypes {
    release {
      isDebuggable = false
      isMinifyEnabled = true
      proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "rules.pro", "consumer-rules.pro")
      signingConfig = signingConfigs.getByName("debug")
    }
  }

  buildFeatures {
    compose = true
  }
}

dependencies {
  implementation(project(":"))
  implementation(platform("androidx.compose:compose-bom:2026.09.00"))
  implementation("androidx.compose.ui:ui")
  implementation("androidx.compose.foundation:foundation")
  implementation("androidx.compose.runtime:runtime")
  implementation("androidx.media3:media3-exoplayer:1.11.1")
  implementation("androidx.media3:media3-exoplayer-hls:1.11.1")
  implementation("androidx.media3:media3-transformer:1.11.1")
  implementation("androidx.media3:media3-effect:1.11.1")
  implementation("androidx.media3:media3-inspector:1.11.1")
  implementation("androidx.media3:media3-datasource-okhttp:1.11.1")
  implementation("androidx.media3:media3-ui-compose:1.11.1")
  implementation("androidx.core:core-ktx:1.19.1")
  implementation("androidx.core:core-telecom:1.1.0")
  implementation("androidx.lifecycle:lifecycle-process:2.10.0")
  implementation("androidx.camera:camera-camera2:1.6.2")
  implementation("androidx.camera:camera-lifecycle:1.6.2")
  implementation("androidx.camera:camera-video:1.6.2")
  implementation("androidx.camera:camera-view:1.6.2")
  implementation("com.squareup.okhttp3:okhttp:5.5.0")
  implementation("io.coil-kt.coil3:coil-compose:3.6.3")
  implementation("io.coil-kt.coil3:coil-gif:3.6.3")
  implementation("net.java.dev.jna:jna:5.19.1@aar")

  // The instrumentation runs inside the app itself, so the test stack is a production dependency here.
  implementation("androidx.activity:activity:1.11.0")
  implementation("androidx.test:core:1.7.0")
  implementation("androidx.test:runner:1.7.0")
  implementation("androidx.test.ext:junit:1.3.0")
  implementation("junit:junit:4.13.2")
}

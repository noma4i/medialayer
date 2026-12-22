package com.noma4i.medialayer

import com.sun.jna.Native
import com.sun.jna.Pointer
import com.sun.jna.Structure
import java.io.File
import java.util.concurrent.TimeUnit
import java.util.zip.ZipFile
import org.junit.Assert.assertTrue
import org.junit.Test

private const val PACKAGE = "com.noma4i.medialayer."

private fun compiledClassNames(): List<String> {
  val root = File(NativeCallbacks::class.java.protectionDomain.codeSource.location.toURI())
  val paths = if (root.isDirectory) {
    root.walkTopDown().filter { it.isFile }.map { it.relativeTo(root).invariantSeparatorsPath }.toList()
  } else {
    ZipFile(root).use { zip -> zip.entries().asSequence().map { it.name }.toList() }
  }
  return paths.filter { it.endsWith(".class") }.map { it.removeSuffix(".class").replace('/', '.') }.filter { it.startsWith(PACKAGE) }
}

private fun Class<*>.callbackParameters(): List<Class<*>> = declaredMethods.filter { it.name == "callback" }.flatMap { it.parameterTypes.toList() }

/** Runs in its own JVM: the only bridge call is [version], so the ffi types hold what loading the bridge left in them. */
object ForeignResultLayoutProbe {
  @JvmStatic
  fun main(args: Array<String>) {
    version()

    val loader = javaClass.classLoader!!
    val method = Regex("UniffiCallbackInterface\\w+Method\\d+")
    val results = compiledClassNames()
      .filter { method.matches(it.removePrefix(PACKAGE)) }
      .flatMap { loader.loadClass(it).callbackParameters() }
      .filter { it.simpleName.startsWith("UniffiForeignFutureComplete") }
      .flatMap { it.callbackParameters() }
      .filter { Structure::class.java.isAssignableFrom(it) }
      .distinct()

    val names = results.map { it.name.removePrefix(PACKAGE) }
    check(names.containsAll(listOf("UniffiForeignFutureResultRustBuffer\$UniffiByValue", "UniffiForeignFutureResultVoid\$UniffiByValue"))) { "found $names" }
    val typeInfo = Structure::class.java.getDeclaredMethod("getTypeInfo").apply { isAccessible = true }
    results.forEach { result ->
      @Suppress("UNCHECKED_CAST")
      val struct = Structure.newInstance(result as Class<Structure>)
      val type = typeInfo.invoke(struct) as Pointer
      val size = if (Native.SIZE_T_SIZE == 8) type.getLong(0) else type.getInt(0).toLong()
      val alignment = type.getShort(Native.SIZE_T_SIZE.toLong())
      check(size == struct.size().toLong() && alignment > 0) { "ffi_type of ${result.name}: size $size of ${struct.size()}, alignment $alignment" }
      println("laid out ${result.name} size=$size alignment=$alignment")
    }
  }
}

class ForeignResultLayoutTest {
  @Test
  fun inv_ffi_20_every_async_callback_result_type_is_laid_out_before_the_first_native_call() {
    val output = File.createTempFile("foreign-result-layout", ".log")
    val child = ProcessBuilder(
      File(System.getProperty("java.home"), "bin/java").path,
      "-Djna.library.path=${System.getProperty("jna.library.path")}",
      "-cp", System.getProperty("java.class.path"),
      ForeignResultLayoutProbe::class.java.name
    ).redirectErrorStream(true).redirectOutput(output).start()
    try {
      val ended = child.waitFor(60, TimeUnit.SECONDS)
      assertTrue("the probe JVM did not end:\n${output.readText()}", ended)
      assertTrue("the probe JVM failed with ${child.exitValue()}:\n${output.readText()}", child.exitValue() == 0)
    } finally {
      child.destroyForcibly()
      output.delete()
    }
  }
}

/*
 * MorphCraft MultiJarLauncher (Java 8 bytecode, --release 8)
 *
 * Inspired by XMCL's MultiJarLauncher (MIT License, Copyright (c) 2023 ci010)
 * and HMCL's ZlibUtils 11-byte deflate probe (GPL-3.0-or-later, The HMCL Authors).
 *
 * Executes a sequence of Forge / NeoForge install processors inside a single JVM process,
 * isolating each processor in its own URLClassLoader (parent = platform/ext classloader)
 * and immediately closing the URLClassLoader after each step to release Windows JAR locks.
 * Supports `@<manifest_file>` to bypass the Windows CreateProcessW 32,767-char argv ceiling.
 */

import java.io.File;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Base64;
import java.util.List;
import java.util.zip.Deflater;

public final class MultiJarLauncher {
    private static final byte[] GOLDEN_ZLIB_VECTOR = new byte[] {
        120, -100, 99, 96, 0, 2, 0, 0, 5, 0, 1
    };

    private MultiJarLauncher() {}

    private static boolean probeStandardZlib() {
        Deflater deflater = new Deflater();
        try {
            deflater.setInput(new byte[5]);
            deflater.finish();
            byte[] buf = new byte[32];
            int len = deflater.deflate(buf);
            if (len != GOLDEN_ZLIB_VECTOR.length) {
                return false;
            }
            for (int i = 0; i < len; i++) {
                if (buf[i] != GOLDEN_ZLIB_VECTOR[i]) {
                    return false;
                }
            }
            return true;
        } finally {
            deflater.end();
        }
    }

    private static List<String> resolveStepPayloads(String[] args) throws Exception {
        if (args.length == 1 && args[0].startsWith("@") && args[0].length() > 1) {
            List<String> lines = Files.readAllLines(
                Paths.get(args[0].substring(1)),
                StandardCharsets.UTF_8
            );
            List<String> filtered = new ArrayList<String>(lines.size());
            for (String line : lines) {
                String trimmed = line.trim();
                if (!trimmed.isEmpty()) {
                    filtered.add(trimmed);
                }
            }
            return filtered;
        }
        return Arrays.asList(args);
    }

    public static void main(String[] args) throws Exception {
        System.out.println("MORPHCRAFT_ZLIB_COMPAT=" + probeStandardZlib());
        System.out.flush();

        List<String> stepPayloads = resolveStepPayloads(args);
        ClassLoader parent = ClassLoader.getSystemClassLoader().getParent();
        for (int i = 0; i < stepPayloads.size(); i++) {
            System.out.println("MORPHCRAFT_STEP_START=" + i);
            System.out.flush();

            String decoded = new String(
                Base64.getDecoder().decode(stepPayloads.get(i)),
                StandardCharsets.UTF_8
            );
            String[] parts = decoded.split("\0", -1);
            if (parts.length < 2) {
                throw new IllegalArgumentException("Malformed processor payload at step " + i);
            }

            String mainClass = parts[0];
            int cpCount = Integer.parseInt(parts[1]);
            if (parts.length < 2 + cpCount) {
                throw new IllegalArgumentException("Malformed classpath count at step " + i);
            }

            URL[] urls = new URL[cpCount];
            for (int c = 0; c < cpCount; c++) {
                urls[c] = new File(parts[2 + c]).toURI().toURL();
            }
            String[] procArgs = Arrays.copyOfRange(parts, 2 + cpCount, parts.length);

            Thread currentThread = Thread.currentThread();
            ClassLoader previousCl = currentThread.getContextClassLoader();
            try (URLClassLoader loader = new URLClassLoader(urls, parent)) {
                currentThread.setContextClassLoader(loader);
                Class<?> entry = Class.forName(mainClass, true, loader);
                Method mainMethod = entry.getMethod("main", String[].class);
                mainMethod.invoke(null, (Object) procArgs);
            } finally {
                currentThread.setContextClassLoader(previousCl);
            }

            System.out.println("MORPHCRAFT_STEP_DONE=" + i);
            System.out.flush();
        }
    }
}

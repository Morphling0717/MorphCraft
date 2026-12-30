/*
 * MorphCraft Transformer Discovery Service (Java 8 bytecode, --release 8)
 *
 * Adapted from HMCL's HMCLTransformerDiscoveryService (GPL-3.0-or-later,
 * Copyright (C) 2013-2026 huangyuhui, Glavo and The HMCL Authors).
 *
 * Enables ModLauncher (Forge 1.13 ~ 1.16.5) to discover OptiFine directly from
 * `store/libraries/` without polluting the instance `mods/` directory.
 */
package org.morphcraft.bridge;

import cpw.mods.modlauncher.serviceapi.ITransformerDiscoveryService;

import java.io.File;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public final class MorphTransformerDiscoveryService implements ITransformerDiscoveryService {
    @Override
    public List<Path> candidates(Path gameDirectory) {
        String raw = System.getProperty("morphcraft.transformer.candidates");
        if (raw == null || raw.isEmpty()) {
            return Collections.emptyList();
        }
        String[] entries = raw.split(File.pathSeparator);
        List<Path> paths = new ArrayList<Path>(entries.length);
        for (String entry : entries) {
            if (entry != null && !entry.isEmpty()) {
                paths.add(Paths.get(entry));
            }
        }
        return paths;
    }
}

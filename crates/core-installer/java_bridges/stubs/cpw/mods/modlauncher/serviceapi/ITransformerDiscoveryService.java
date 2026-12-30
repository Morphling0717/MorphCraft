// Compile-time-only SPI stub matching cpw.mods.modlauncher.serviceapi.ITransformerDiscoveryService.
// Never packaged into MorphTransformerDiscoveryService-1.0.jar!
package cpw.mods.modlauncher.serviceapi;

import java.nio.file.Path;
import java.util.List;

public interface ITransformerDiscoveryService {
    List<Path> candidates(Path gameDirectory);
}

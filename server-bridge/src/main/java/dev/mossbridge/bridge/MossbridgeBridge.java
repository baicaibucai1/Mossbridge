package dev.mossbridge.bridge;

import net.neoforged.fml.common.Mod;

@Mod(MossbridgeBridge.MODID)
public final class MossbridgeBridge {
    public static final String MODID = "mossbridge_bridge";

    public MossbridgeBridge() {
        BridgeConfig.logStartup();
    }
}

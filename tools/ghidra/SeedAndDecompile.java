// Seed function entries from a file, then decompile a list of addresses.
//
// A memory dump imported as a raw binary has no function table, so Ghidra's
// default analysis scans every byte - including, for this image, 8.7 MB of
// .rdata and .data that is not code at all. That is where the hour goes and
// where every "Unable to read bytes" warning comes from.
//
// The PE headers survive in the dump, so the real .text extent is known, and
// every direct call target and vtable slot pointing into .text is a function
// entry. Seeding those and skipping auto-analysis gets the same decompilation
// for the parts that matter, in minutes.
import ghidra.app.script.GhidraScript;
import ghidra.app.decompiler.*;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.Function;
import ghidra.program.model.mem.MemoryBlock;
import java.io.*;
import java.nio.file.*;
import java.util.*;

public class SeedAndDecompile extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] a = getScriptArgs();
        String seedFile = a[0], outFile = a[1];

        // Only .text may execute; the rest must not be disassembled. Written
        // for PES 2013's image; a later title's own extent goes in
        // SEED_TEXT_LO/SEED_TEXT_HI rather than a forked copy of this file -
        // seed-functions.py prints the range it used as a comment on its
        // output, which is where these two values come from.
        long textLo = Long.decode(System.getenv().getOrDefault("SEED_TEXT_LO", "0x401000"));
        long textHi = Long.decode(System.getenv().getOrDefault("SEED_TEXT_HI", "0x13f5e81"));
        for (MemoryBlock b : currentProgram.getMemory().getBlocks()) {
            long s = b.getStart().getOffset();
            boolean code = (s >= textLo && s < textHi);
            b.setExecute(code);
            b.setWrite(!code);
        }

        List<String> seeds = Files.readAllLines(Paths.get(seedFile));
        int made = 0, tried = 0;
        for (String line : seeds) {
            line = line.trim();
            if (line.isEmpty() || line.startsWith("#")) continue;
            long v = Long.decode(line);
            if (v < textLo || v >= textHi) continue;
            tried++;
            Address addr = toAddr(v);
            if (getFunctionAt(addr) != null) continue;
            try {
                disassemble(addr);
                if (createFunction(addr, null) != null) made++;
            } catch (Exception e) { /* garbage seed; skip */ }
            if (monitor.isCancelled()) break;
        }
        println("seeds in .text: " + tried + "   functions created: " + made);

        PrintWriter out = new PrintWriter(new FileWriter(outFile));
        DecompInterface di = new DecompInterface();
        di.openProgram(currentProgram);
        for (int i = 2; i < a.length; i++) {
            Address addr = toAddr(Long.decode(a[i]));
            Function f = getFunctionContaining(addr);
            if (f == null) { out.println("// " + a[i] + ": no function"); continue; }
            out.println("// ==== " + a[i] + "  " + f.getName() + "  entry=" + f.getEntryPoint() + " ====");
            DecompileResults r = di.decompileFunction(f, 180, monitor);
            out.println(r.decompileCompleted() ? r.getDecompiledFunction().getC()
                                               : "// failed: " + r.getErrorMessage());
            out.println();
        }
        out.close();
        println("wrote " + outFile);
    }
}

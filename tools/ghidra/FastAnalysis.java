// Turn off the analyzers that cost time and give nothing back for this job.
//
// What is wanted from analysis is function boundaries: where each function
// starts and ends, so a caller can be named. Disassembly and function discovery
// produce those. `Decompiler Parameter ID` then decompiles **every function in
// the image** to infer signatures, which on a 16 MB `.text` means the whole game
// engine - rendering, audio, physics - for a protocol that lives in one or two
// megabytes of it. It contributes nothing to boundaries.
//
// On a dumped image it is worse than merely slow. The dump is a window, so the
// decompiler keeps following flow into memory that was never captured and logs
// a warning for each one.
//
// Run as a `-preScript`, before analysis starts.
import ghidra.app.script.GhidraScript;

public class FastAnalysis extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] off = {
            "Decompiler Parameter ID",
            "Decompiler Switch Analysis",
            "Call Convention ID",
            // Resources the dump does not contain; the window stops before .rsrc.
            "Create Address Tables",
            "Embedded Media",
        };
        for (String name : off) {
            setAnalysisOption(currentProgram, name, "false");
            println("disabled: " + name);
        }
    }
}

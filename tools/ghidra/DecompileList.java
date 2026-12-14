// Decompile a list of addresses given in the script arguments and write the C
// to one file. Java rather than Python because Ghidra 12 compiles .java
// scripts itself and needs no extra runtime in the container.
import ghidra.app.script.GhidraScript;
import ghidra.app.decompiler.*;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.Function;
import java.io.*;

public class DecompileList extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        if (args.length < 1) { println("usage: DecompileList <out> <addr>..."); return; }
        PrintWriter out = new PrintWriter(new FileWriter(args[0]));
        DecompInterface di = new DecompInterface();
        di.openProgram(currentProgram);
        for (int i = 1; i < args.length; i++) {
            Address a = currentProgram.getAddressFactory().getAddress(args[i]);
            Function f = getFunctionContaining(a);
            if (f == null) {
                // Reached only through a pointer, so nothing created it. Treat
                // the address as an entry: disassemble from it and make one.
                disassemble(a);
                f = createFunction(a, null);
            }
            if (f == null) {
                out.println("// " + args[i] + ": no function found");
                continue;
            }
            out.println("// ==== " + args[i] + "  " + f.getName()
                        + "  entry=" + f.getEntryPoint() + " ====");
            DecompileResults r = di.decompileFunction(f, 120, monitor);
            out.println(r.decompileCompleted()
                        ? r.getDecompiledFunction().getC()
                        : "// decompile failed: " + r.getErrorMessage());
            out.println();
        }
        out.close();
        println("wrote " + args[0]);
    }
}

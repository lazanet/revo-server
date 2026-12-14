// Dump every function Ghidra knows: entry, body extent, and callers.
//
// A seed list is deliberately a superset, so bisecting it gives wrong function
// starts and attributes code to a neighbour. Ghidra has the real bodies after
// the seeds are turned into functions, and this is how the rest of the pipeline
// gets them.
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.AddressSetView;
import ghidra.program.model.listing.Function;
import ghidra.program.model.symbol.Reference;
import java.io.*;
import java.util.*;

public class FunctionBounds extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] a = getScriptArgs();
        PrintWriter out = new PrintWriter(new FileWriter(a[0]));
        for (Function f : currentProgram.getFunctionManager().getFunctions(true)) {
            AddressSetView body = f.getBody();
            StringBuilder callers = new StringBuilder();
            for (Function c : f.getCallingFunctions(monitor)) {
                callers.append(callers.length() == 0 ? "" : ",");
                callers.append("0x").append(c.getEntryPoint());
            }
            out.println("0x" + f.getEntryPoint()
                        + "\t0x" + body.getMinAddress()
                        + "\t0x" + body.getMaxAddress()
                        + "\t" + callers);
            if (monitor.isCancelled()) break;
        }
        out.close();
        println("wrote " + a[0]);
    }
}

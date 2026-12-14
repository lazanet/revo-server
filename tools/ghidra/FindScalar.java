// Find every instruction whose scalar operand equals one of the given
// values, using Ghidra's own instruction decode rather than a raw byte scan.
//
// A byte-level scan for a little-endian constant matches any four bytes that
// happen to equal it, including the middle of an unrelated instruction or a
// data table; that produced obvious garbage when decompiled. Scanning
// Ghidra's own decoded instructions after full analysis only matches real
// operands.
//
//   analyzeHeadless <proj> <name> -process <bin> -noanalysis \
//     -scriptPath tools/ghidra -postScript FindScalar.java <hex-value>...
//
//@category PES
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.Function;
import ghidra.program.model.listing.Instruction;
import ghidra.program.model.listing.InstructionIterator;
import ghidra.program.model.scalar.Scalar;
import java.util.HashSet;
import java.util.Set;

public class FindScalar extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        Set<Long> wanted = new HashSet<>();
        for (String a : args) {
            wanted.add(Long.decode(a));
        }
        InstructionIterator it = currentProgram.getListing().getInstructions(true);
        int n = 0;
        while (it.hasNext() && !monitor.isCancelled()) {
            Instruction ins = it.next();
            for (int i = 0; i < ins.getNumOperands(); i++) {
                for (Object obj : ins.getOpObjects(i)) {
                    if (obj instanceof Scalar) {
                        long v = ((Scalar) obj).getValue();
                        if (wanted.contains(v)) {
                            Address at = ins.getAddress();
                            Function f = getFunctionContaining(at);
                            println(String.format("%s  %-30s in %s", at, ins.toString(),
                                f == null ? "(no function)" : f.getName() + " @ " + f.getEntryPoint()));
                            n++;
                        }
                    }
                }
            }
        }
        println("matches: " + n);
    }
}

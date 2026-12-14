// Print every reference to an address, using Ghidra's own reference model.
//
// `tools/xref-pe32.py` finds a cross-reference by scanning for the target's
// virtual address written little-endian, which is how a 32-bit image addresses
// *data*. It cannot see a `call rel32`, because that encodes a displacement and
// not an address - so a function called directly looks unreferenced, and this
// project has twice concluded "nothing calls this" from that silence when the
// real answer was "the scan cannot see it".
//
// Ghidra has already resolved those during analysis. This asks it.
//
//   decompile.sh's sibling:
//   analyzeHeadless <proj> <name> -process <bin> -noanalysis \
//     -scriptPath tools/ghidra -postScript Xrefs.java <addr>...
//
//@category PES
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.Function;
import ghidra.program.model.symbol.Reference;
import ghidra.program.model.symbol.ReferenceIterator;

public class Xrefs extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        if (args.length == 0) {
            println("Xrefs: give one or more addresses");
            return;
        }
        for (String arg : args) {
            Address target = toAddr(Long.decode(arg).longValue());
            println("== references to " + target);
            ReferenceIterator refs =
                currentProgram.getReferenceManager().getReferencesTo(target);
            int n = 0;
            while (refs.hasNext()) {
                Reference r = refs.next();
                Address from = r.getFromAddress();
                Function f = getFunctionContaining(from);
                // The containing function is what a reader actually wants: the
                // raw address alone means another lookup every time.
                println(String.format("   %s  %-14s in %s",
                    from,
                    r.getReferenceType().getName(),
                    f == null ? "(no function)" : f.getName() + " @ " + f.getEntryPoint()));
                n++;
            }
            if (n == 0) {
                println("   none - and this is Ghidra's answer, not a scan's");
            }
        }
    }
}

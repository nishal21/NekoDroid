package androidx.fragment.app;

public class FragmentTransaction {
    public FragmentTransaction replace(int id, Fragment fragment) {
        throw new RuntimeException("transaction bytecode");
    }

    public int commit() {
        throw new RuntimeException("transaction bytecode");
    }
}

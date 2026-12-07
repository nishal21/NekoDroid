package androidx.appcompat.app;

public class AppCompatActivity extends android.app.Activity {
    public AppCompatActivity() {
        throw new RuntimeException("appcompat bytecode");
    }

    public androidx.fragment.app.FragmentManager getSupportFragmentManager() {
        throw new RuntimeException("appcompat bytecode");
    }
}

package com.neko.counter;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.util.Log;
import android.view.View;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.TextView;
import android.widget.Toast;

public class MainActivity extends Activity {
    private static final String TAG = "Counter";
    private int count = 0;
    private long totalTaps = 0L;
    private TextView label;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_main);
        label = (TextView) findViewById(R.id.count_label);
        final EditText name = (EditText) findViewById(R.id.name_input);
        final CheckBox doubleMode = (CheckBox) findViewById(R.id.double_mode);

        Button inc = (Button) findViewById(R.id.inc_button);
        inc.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                count += doubleMode.isChecked() ? 2 : 1;
                totalTaps++;
                update();
            }
        });

        findViewById(R.id.reset_button).setOnClickListener(v -> {
            count = 0;
            update();
            Toast.makeText(this, R.string.reset_done, Toast.LENGTH_SHORT).show();
        });

        findViewById(R.id.greet_button).setOnClickListener(v -> {
            String n = name.getText().toString().trim();
            if (n.isEmpty()) {
                n = getString(R.string.anon);
            }
            TextView greeting = (TextView) findViewById(R.id.greeting);
            greeting.setText("Hello, " + n + "!");
            Log.i(TAG, "greeted " + n);
        });

        findViewById(R.id.stats_button).setOnClickListener(v -> {
            Intent intent = new Intent(this, StatsActivity.class);
            intent.putExtra("count", count);
            intent.putExtra("taps", totalTaps);
            startActivity(intent);
        });

        Log.d(TAG, "onCreate done, fib(20)=" + MathUtil.fib(20));
        update();
    }

    private void update() {
        label.setText(String.valueOf(count));
        label.setTextColor(count % 2 == 0 ? 0xFF3F51B5 : 0xFFE91E63);
    }
}

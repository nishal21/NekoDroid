package com.neko.counter;

import android.app.Activity;
import android.os.Bundle;
import android.widget.LinearLayout;
import android.widget.TextView;

public class StatsActivity extends Activity {
    interface Row {
        String render();
    }

    static abstract class BaseRow implements Row {
        protected final String key;

        BaseRow(String key) {
            this.key = key;
        }

        abstract String value();

        @Override
        public String render() {
            return key + ": " + value();
        }
    }

    static final class ValueRow extends BaseRow {
        private final String value;

        ValueRow(String key, String value) {
            super(key);
            this.value = value;
        }

        @Override
        String value() {
            return value;
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_stats);
        int count = getIntent().getIntExtra("count", 0);
        long taps = getIntent().getLongExtra("taps", 0L);

        TextView header = (TextView) findViewById(R.id.stats_header);
        header.setText("Count is " + count);

        Row[] rows = new Row[] {
            new ValueRow("taps", Long.toString(taps)),
            new ValueRow("fib(count)", String.valueOf(MathUtil.fib(Math.min(count, 60)))),
            new ValueRow("describe", MathUtil.describe(count)),
            new ValueRow("rank", MathUtil.rank(count > 10 ? "high" : count > 3 ? "mid" : "low")),
            new ValueRow("10 / count", String.valueOf(MathUtil.safeDivide(10, count))),
            new ValueRow("parse", String.valueOf(MathUtil.parseOr("x" + count, -7))),
            new ValueRow("primes", java.util.Arrays.toString(MathUtil.PRIMES)),
            new ValueRow("pi-ish", String.format("%.3f", Math.PI * count)),
        };

        LinearLayout list = (LinearLayout) findViewById(R.id.stats_list);
        StringBuilder all = new StringBuilder();
        for (Row row : rows) {
            TextView tv = new TextView(this);
            tv.setText(row.render());
            tv.setTextSize(18f);
            list.addView(tv);
            all.append(row.render()).append('\n');
        }
        android.util.Log.i("Stats", all.toString().trim());

        findViewById(R.id.back_button).setOnClickListener(v -> finish());
    }
}

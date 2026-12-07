package com.neko.counter;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

public final class MathUtil {
    static final int[] PRIMES;
    private static final Map<Integer, Long> MEMO = new HashMap<>();

    static {
        List<Integer> found = new ArrayList<>();
        for (int i = 2; found.size() < 10; i++) {
            boolean prime = true;
            for (int d = 2; d * d <= i; d++) {
                if (i % d == 0) {
                    prime = false;
                    break;
                }
            }
            if (prime) {
                found.add(i);
            }
        }
        PRIMES = new int[found.size()];
        for (int i = 0; i < PRIMES.length; i++) {
            PRIMES[i] = found.get(i);
        }
    }

    private MathUtil() {}

    public static long fib(int n) {
        if (n < 2) {
            return n;
        }
        Long cached = MEMO.get(n);
        if (cached != null) {
            return cached;
        }
        long v = fib(n - 1) + fib(n - 2);
        MEMO.put(n, v);
        return v;
    }

    public static String describe(int n) {
        switch (n % 3) {
            case 0:
                return "fizz";
            case 1:
                return "one-ish";
            default:
                return "other";
        }
    }

    public static String rank(String level) {
        switch (level) {
            case "low":
                return "bronze";
            case "mid":
                return "silver";
            case "high":
                return "gold";
            default:
                return "none";
        }
    }

    public static int safeDivide(int a, int b) {
        try {
            return a / b;
        } catch (ArithmeticException e) {
            return -1;
        }
    }

    public static int parseOr(String s, int fallback) {
        try {
            return Integer.parseInt(s);
        } catch (NumberFormatException e) {
            return fallback;
        }
    }
}

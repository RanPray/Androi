package com.androi;

/** Version names: 0.10 is above 0.9, and a release's tag may begin with v. */
final class Version {
    static boolean above(String a, String b) {
        String[] x = a.replaceFirst("^v", "").split("\\."), y = b.split("\\.");
        for (int i = 0; i < Math.max(x.length, y.length); i++) {
            int n = part(x, i), m = part(y, i);
            if (n != m) return n > m;
        }
        return false;
    }

    private static int part(String[] v, int i) {
        try { return i < v.length ? Integer.parseInt(v[i]) : 0; } catch (NumberFormatException e) { return 0; }
    }

    /** The check of the above, for the workflow: java Version.java */
    public static void main(String[] args) {
        String[][] above = { { "v0.2", "0.1" }, { "0.10", "0.9" }, { "1.0", "0.9.9" }, { "0.1.1", "0.1" } };
        for (String[] p : above) if (!above(p[0], p[1]) || above(p[1], p[0].replace("v", ""))) throw new AssertionError(p[0] + " " + p[1]);
        if (above("0.1", "0.1") || above("0.1.0", "0.1") || above("nightly", "0.1") || above("", "0.1")) throw new AssertionError("not above");
    }
}

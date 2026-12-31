package com.androi;

/** Version names: 0.10 is above 0.9, a release's tag may begin with v, and 0.4 is above the testers' "0.4 Finale Tester". */
final class Version {
    static boolean above(String a, String b) {
        String[] x = a.replaceFirst("^v", "").split(" ")[0].split("\\."), y = b.split(" ")[0].split("\\.");
        for (int i = 0; i < Math.max(x.length, y.length); i++) {
            int n = part(x, i), m = part(y, i);
            if (n != m) return n > m;
        }
        return b.contains(" ") && !a.contains(" ");
    }

    private static int part(String[] v, int i) {
        try { return i < v.length ? Integer.parseInt(v[i]) : 0; } catch (NumberFormatException e) { return 0; }
    }

    /** The check of the above, for the workflow: java Version.java */
    public static void main(String[] args) {
        String[][] above = { { "v0.2", "0.1" }, { "0.10", "0.9" }, { "1.0", "0.9.9" }, { "0.1.1", "0.1" }, { "v0.4", "0.4 Finale Tester" }, { "v0.4.1", "0.4" }, { "0.5", "0.4.1" }, { "v0.4.1", "0.4.1 Tester" }, { "0.4.1 Tester", "0.4" }, { "0.4 Finale Tester", "0.3" } };
        for (String[] p : above) if (!above(p[0], p[1]) || above(p[1], p[0].replace("v", ""))) throw new AssertionError(p[0] + " " + p[1]);
        if (above("0.1", "0.1") || above("0.1.0", "0.1") || above("nightly", "0.1") || above("", "0.1") || above("v0.3", "0.4 Finale Tester") || above("v0.4", "0.4.1 Tester")) throw new AssertionError("not above");
    }
}

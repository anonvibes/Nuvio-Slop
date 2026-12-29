import java.io.IOException;
import java.util.Collections;
import java.util.List;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * Loads every class of the app without running any of it, and fails if Java refuses one. The Kotlin
 * compiler accepts some classes that Java does not, such as one whose constructor takes more than 255
 * values. Without this check that shows only when somebody opens the screen or video that needs the class.
 *
 *   java -cp <all staged libraries> CheckAppClasses.java <app library>
 */
class CheckAppClasses {
    public static void main(String[] args) throws IOException {
        ClassLoader app = CheckAppClasses.class.getClassLoader();
        List<String> names;
        try (ZipFile zip = new ZipFile(args[0])) {
            names = Collections.list(zip.entries()).stream().map(ZipEntry::getName)
                .filter(name -> name.startsWith("com/nuvio/") && name.endsWith(".class"))
                .map(name -> name.substring(0, name.length() - ".class".length()).replace('/', '.'))
                .toList();
        }
        if (names.isEmpty()) throw new IOException("No app classes in " + args[0]);
        int refused = 0;
        for (String name : names) {
            try {
                // Asking for the methods makes Java check the code of the class as well.
                Class.forName(name, false, app).getDeclaredMethods();
            } catch (ClassNotFoundException | LinkageError error) {
                refused++;
                System.err.println(name + ": " + error);
            }
        }
        if (refused > 0) {
            System.err.println("Java refuses " + refused + " of " + names.size() + " app classes.");
            System.exit(1);
        }
        System.out.println("Java accepts all " + names.size() + " app classes.");
    }
}

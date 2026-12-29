import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.Collections;
import java.util.Deque;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.stream.Stream;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipOutputStream;

/**
 * Rewrites the staged Material icons library so that it holds only the icons the app uses: about 100 of
 * 11,000, or 0.3 MB instead of 38 MB. Every icon is a class of its own, and compiled code that uses one
 * contains its full name, so searching the other staged libraries for those names finds them all.
 *
 *   java KeepUsedIcons.java <folder with the staged libraries>
 */
class KeepUsedIcons {
    private static final Pattern ICON = Pattern.compile("androidx/compose/material/icons/[\\w$/]+");

    public static void main(String[] args) throws IOException {
        List<Path> libraries;
        try (Stream<Path> files = Files.list(Path.of(args[0]))) {
            libraries = files.filter(file -> file.toString().endsWith(".jar")).toList();
        }
        Path icons = libraries.stream()
            .filter(file -> file.getFileName().toString().contains("material-icons-extended"))
            .findFirst().orElseThrow(() -> new IOException("The Material icons library is not staged"));

        Deque<String> wanted = new ArrayDeque<>();
        for (Path library : libraries) {
            if (library.equals(icons)) continue;
            try (ZipFile zip = new ZipFile(library.toFile())) {
                for (ZipEntry entry : Collections.list(zip.entries())) {
                    if (entry.getName().endsWith(".class")) addIconNames(zip.getInputStream(entry).readAllBytes(), wanted);
                }
            }
        }

        Map<String, byte[]> kept = new TreeMap<>();
        int total = 0;
        try (ZipFile zip = new ZipFile(icons.toFile())) {
            while (!wanted.isEmpty()) {
                String name = wanted.pop() + ".class";
                ZipEntry entry = zip.getEntry(name);
                // The small "core" icons live in another library, which stays whole.
                if (entry == null || kept.containsKey(name)) continue;
                kept.put(name, zip.getInputStream(entry).readAllBytes());
                addIconNames(kept.get(name), wanted);
            }
            for (ZipEntry entry : Collections.list(zip.entries())) {
                if (entry.isDirectory()) continue;
                total++;
                if (!entry.getName().endsWith(".class")) kept.put(entry.getName(), zip.getInputStream(entry).readAllBytes());
            }
        }

        long before = Files.size(icons);
        try (ZipOutputStream out = new ZipOutputStream(Files.newOutputStream(icons))) {
            for (Map.Entry<String, byte[]> file : kept.entrySet()) {
                out.putNextEntry(new ZipEntry(file.getKey()));
                out.write(file.getValue());
                out.closeEntry();
            }
        }
        System.out.printf("Kept %d of %d icon files: %d KB instead of %d KB.%n",
            kept.size(), total, Files.size(icons) / 1000, before / 1000);
    }

    private static void addIconNames(byte[] classFile, Deque<String> names) {
        Matcher icon = ICON.matcher(new String(classFile, StandardCharsets.ISO_8859_1));
        while (icon.find()) names.add(icon.group());
    }
}

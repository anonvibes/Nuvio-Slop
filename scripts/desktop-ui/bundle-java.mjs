import { existsSync, readFileSync, writeFileSync, readdirSync, mkdirSync, copyFileSync, statSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

const root = fileURLToPath(new URL('../../', import.meta.url));
const backend = path.join(root, 'desktop-ui/src-tauri/resources/backend');
const runtime = path.join(backend, 'runtime');
const jars = readdirSync(path.join(backend, 'lib')).filter(name => name.endsWith('.jar'));
if (!jars.length) throw new Error('Stage the Kotlin bridge before bundling Java.');
writeFileSync(path.join(backend, 'classpath.txt'), jars.map(name => 'lib/' + name).join(path.delimiter));
// The classes Java loads at startup. The app turns this list into a class data sharing archive on the
// user's computer (cds.rs); Java 17 will not accept one that was built in another folder.
copyFileSync(path.join(root, 'scripts/desktop-ui/cds-classes.lst'), path.join(backend, 'cds-classes.lst'));
if (!process.env.JAVA_HOME) throw new Error('JAVA_HOME must point to the release JDK.');
const icons = spawnSync(path.join(process.env.JAVA_HOME, 'bin', process.platform === 'win32' ? 'java.exe' : 'java'), [path.join(root, 'scripts/desktop-ui/KeepUsedIcons.java'), path.join(backend, 'lib')], { stdio: 'inherit' });
if (icons.error || icons.status !== 0) throw new Error('Failed to trim the icon library: ' + (icons.error?.message ?? icons.status));
if (!existsSync(runtime)) {
  const modules = ['java.base', 'java.desktop', 'java.instrument', 'java.logging', 'java.management', 'java.naming', 'java.net.http', 'java.prefs', 'java.sql', 'java.xml', 'jdk.accessibility', 'jdk.charsets', 'jdk.crypto.ec', 'jdk.httpserver', 'jdk.management', 'jdk.net', 'jdk.security.auth', 'jdk.unsupported', 'jdk.zipfs'];
  const result = spawnSync(path.join(process.env.JAVA_HOME, 'bin', process.platform === 'win32' ? 'jlink.exe' : 'jlink'), ['--add-modules', modules.join(','), '--strip-debug', '--no-header-files', '--no-man-pages', '--output', runtime], { stdio: 'inherit' });
  if (result.error || result.status !== 0) throw new Error('Failed to bundle Java: ' + (result.error?.message ?? result.status));
}
const stockJava = path.join(runtime, 'bin', process.platform === 'win32' ? 'java.exe' : 'java');
const result = spawnSync(stockJava, ['-version'], { stdio: 'inherit' });
if (result.error || result.status !== 0) throw new Error('The bundled Java runtime cannot run.');
if (process.platform === 'win32') {
  const build = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(root, 'scripts/desktop-ui/build-windows-launcher.ps1'), '-RuntimeDirectory', runtime], { stdio: 'inherit' });
  if (build.error || build.status !== 0) throw new Error('Failed to build branded backend launcher: ' + (build.error?.message ?? build.status));
}
const java = process.platform === 'win32' ? path.join(runtime, 'bin', 'Nuvio.exe') : stockJava;
const native = path.join(backend, 'native');
mkdirSync(native, { recursive: true });
const nativeFiles = readdirSync(native, { recursive: true }).map(String);
const expected = process.platform === 'win32' ? ['player_bridge.dll', 'libmpv-2.dll', 'WebView2Loader.dll'] : process.platform === 'darwin' ? ['libplayer_bridge.dylib', 'libmpv.2.dylib'] : [];
for (const name of expected) {
  const file = nativeFiles.find(file => path.basename(file) === name);
  if (!file) throw new Error(`Packaged native runtime is missing ${name}`);
  if (statSync(path.join(native, file)).size < 1000) throw new Error(`${name} is only a Git LFS placeholder. Run "git lfs pull" and stage again.`);
}
const classPath = jars.map(name => path.join(backend, 'lib', name)).join(path.delimiter);
// Empty stdin must reach the entry point and fail its token guard. This checks
// the actual staged JARs without starting a UI, account session or HTTP server.
const smoke = spawnSync(java, ['-cp', classPath, 'com.nuvio.desktop.bridge.MainKt'], { input: '', encoding: 'utf8', timeout: 15000 });
if (smoke.error || smoke.status === 0 || !smoke.stderr?.includes('Missing bridge token on stdin')) throw new Error('Packaged Kotlin bridge entry point cannot load: ' + (smoke.error?.message ?? smoke.stderr));
const appJar = jars.find(name => name.includes('composeApp'));
const classes = spawnSync(path.join(process.env.JAVA_HOME, 'bin', process.platform === 'win32' ? 'java.exe' : 'java'), ['-cp', classPath, path.join(root, 'scripts/desktop-ui/CheckAppClasses.java'), path.join(backend, 'lib', appJar)], { stdio: 'inherit' });
if (classes.error || classes.status !== 0) throw new Error('Some app classes cannot load: ' + (classes.error?.message ?? 'they are listed above'));
if (process.platform === 'win32') {
  const tests = spawnSync(process.execPath, ['--test', path.join(root, 'scripts/desktop-ui/windows-launcher.test.mjs')], { stdio: 'inherit' });
  if (tests.error || tests.status !== 0) throw new Error('Branded backend launcher integration tests failed.');
}
console.log(`Staged ${jars.length} backend JARs and a private Java runtime.`);

import { ArrowRight } from "lucide-react";
import Image from "next/image";
import { CodeBlock } from "@/components/code-block";
import { GithubMark } from "@/components/icons/github";
import { SiteFooter } from "@/components/site-footer";
import { SiteHeader } from "@/components/site-header";
import { AnimatedShinyText } from "@/components/ui/animated-shiny-text";
import { Badge } from "@/components/ui/badge";
import { BlurFade } from "@/components/ui/blur-fade";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { GridPattern } from "@/components/ui/grid-pattern";
import { LATEST_RELEASE, REPO, SUPPORT_EMAIL } from "@/lib/nav";

/** Every claim below is taken from README.md, SECURITY.md and docs/DESIGN.md in the repository. */
const FACTS: { term: string; value: string }[] = [
  { term: "Vault cipher", value: "AES-256-GCM" },
  { term: "Key derivation", value: "Argon2id, 256 MiB, 3 passes" },
  { term: "Network code", value: "None" },
  { term: "Runs on", value: "Windows, macOS, Linux" },
];

const PROTECTS: { title: string; body: string }[] = [
  {
    title: "Someone who copies the vault file",
    body: "The entries are sealed with AES-256-GCM under a random 256-bit data key, with a fresh key derived for every save. That data key is stored only sealed under a key derived from your master password with Argon2id (256 MiB, 3 passes), so every guess costs that memory and time. New passwords must be at least 15 characters and not on a list of leaked ones. A weak password is still the weak point.",
  },
  {
    title: "Someone who edits the vault file",
    body: "Every byte of the header is authenticated. A file with a lowered cost, a swapped salt or any other change fails to open; it never opens weakened.",
  },
  {
    title: "Old passwords and recovery keys",
    body: "Changing the password, or making, replacing or using a recovery key, seals a new data key. An old password opens only copies made before the change.",
  },
  {
    title: "The network",
    body: "The app has no HTTP client and no network code. Its content security policy allows connect-src ipc: only, so the window cannot make a request even if asked to.",
  },
  {
    title: "Clipboard and screen",
    body: "A copied value is cleared after 30 seconds and kept out of clipboard history where the system allows. One value is shown at a time. The window is hidden from screenshots on Windows and macOS.",
  },
  {
    title: "Someone at your unlocked computer, partly",
    body: "The vault locks after 5 minutes idle and on close. Exporting, changing the password and deleting everything ask for the password again.",
  },
];

const WONT: string[] = [
  "Malware already running as you. A program that can read your keystrokes or your screen can read your vault as you use it.",
  "A weak or reused master password, against someone holding a copy of the file.",
  "A recovery key someone finds. It opens the vault as fully as the password does.",
  "An older copy of the vault put back by someone with write access to your files.",
  "Sync. Nothing leaves the computer, so the vault is not on your phone or your other computers.",
  "Screen capture on Linux, or macOS Universal Clipboard.",
];

const KEYS: { step: string; title: string; body: string }[] = [
  {
    step: "1",
    title: "Your password becomes a key",
    body: "Argon2id turns the master password and a random salt into a 256-bit key, using 256 MiB of memory and 3 passes.",
  },
  {
    step: "2",
    title: "That key wraps a random data key",
    body: "A random 256-bit data key is stored only wrapped: under the password's key and, if you made one, under a key derived from your 256-bit recovery key.",
  },
  {
    step: "3",
    title: "The data key seals your entries",
    body: "Your entries are sealed with AES-256-GCM under a key derived from the data key for that one save. The header is authenticated, so an edited file fails to open.",
  },
];

const PLATFORMS: { name: string; file: string }[] = [
  {
    name: "Windows 10 / 11, x64",
    file: "exe: the whole app, no installer, no admin rights",
  },
  { name: "macOS", file: "dmg: ad-hoc signed, not notarized" },
  { name: "Linux, x86_64", file: "AppImage, or deb for Debian and Ubuntu" },
];

const VERIFY = `# Linux
sha512sum -c --ignore-missing SHA512SUMS.txt
# macOS
shasum -a 512 -c SHA512SUMS.txt --ignore-missing
# Windows, PowerShell: must equal the file's line in SHA512SUMS.txt
(Get-FileHash .\\<file> -Algorithm SHA512).Hash.ToLower()
# Any system with the GitHub CLI: proves where it was built
gh attestation verify <file> --repo akshit-bansal11/salted`;

const VERIFY_STEPS: string[] = [
  "From the latest release, download your system's file, SHA512SUMS.txt and SHA512SUMS.txt.sig into one folder.",
  "Compare the file's SHA-512 hash with its line in SHA512SUMS.txt (commands beside this list).",
  "If you have the GitHub CLI, run the attestation check. It proves the file was built by this repository's release workflow.",
  "SHA512SUMS.txt.sig carries the Ed25519 and ML-DSA-87 signatures. Once Salted is installed, Settings, then Check a downloaded update, verifies a later download against the key built into the app. Both signatures must verify.",
];

const FAQ: { q: string; a: string }[] = [
  {
    q: "I forgot my master password. Can you reset it?",
    a: "No. There is no server, no account, no hint and no reset by email. If you made a recovery key, it opens the vault and lets you set a new password. If you did not, the vault stays closed.",
  },
  {
    q: "What is the recovery key?",
    a: "A 52-character key, shown once at setup, that you type back to prove you saved it. Write it on paper and keep it apart from the computer. It opens the vault as fully as the password does, so replace it in Settings if someone may have seen it. Choosing no recovery key is allowed.",
  },
  {
    q: "How do I back up my vault?",
    a: "Settings, then Export backup. It writes the encrypted vault file, which opens with the password or recovery key that was current when you exported. Restore from the first screen on a computer with no vault. Delete old backups after changing credentials, because they still open with the credentials they had.",
  },
  {
    q: "Where does Salted keep my files?",
    a: "Windows: %LOCALAPPDATA%\\Salted. macOS: ~/Library/Application Support/Salted. Linux: ~/.local/share/salted. The vault is a single file there, with its previous version beside it.",
  },
  {
    q: "Why does Windows or macOS warn me on first run?",
    a: "No build is code-signed, because that costs money every year. SmartScreen asks first: More info, then Run anyway. On macOS use System Settings, Privacy & Security, Open Anyway. That is why the checksum and the build attestation matter.",
  },
  {
    q: "Has it been audited?",
    a: "No independent security audit has been done. The primitives come from RustCrypto and dalek crates. How Salted combines them has been reviewed only by its maintainers. The macOS and Linux builds pass CI but have not been run on real machines by the maintainer.",
  },
  {
    q: "Does Salted follow CNSA 2.0?",
    a: "Its algorithms do: AES-256-GCM for the vault, SHA-512 for release checksums, and ML-DSA-87 (with Ed25519 beside it) for release signatures. It needs no ML-KEM-1024, because nothing is ever exchanged over a network, and it does not use LMS or XMSS, whose one-time keys break if signing state is ever reused. The code is open-source RustCrypto and dalek crates, not a FIPS 140-3 validated module. Argon2id is outside CNSA and is kept because it resists GPU and ASIC guessing better than PBKDF2.",
  },
  {
    q: "I used an earlier 1.0 build. Does my vault still open?",
    a: "Yes. The first unlock moves it to the current format (AES-256-GCM, Argon2id 256 MiB). If it had a recovery key, you are shown a new one to save, and the old one stops working; backups you exported before still open with the old key, so delete them once you have a new backup.",
  },
  {
    q: "Can I move a vault from Saltcellar 1.x?",
    a: "No. Salted 1.0.0 was rebuilt from scratch and does not read the vaults or backups of the earlier app.",
  },
  {
    q: "How do I get help?",
    a: `Email ${SUPPORT_EMAIL}. Describe what you did and the message you saw. Never send your master password, recovery key or vault file: nobody needs them to help, and nobody can open your vault for you.`,
  },
];

function Heading({
  eyebrow,
  title,
  children,
}: {
  eyebrow: string;
  title: string;
  children?: React.ReactNode;
}) {
  return (
    <BlurFade>
      <p className="text-saffron-ink text-[0.9375rem] font-bold">{eyebrow}</p>
      <h2 className="mt-2 max-w-[22ch] text-[2rem] leading-[1.08] font-black tracking-[-0.02em] md:text-5xl">
        {title}
      </h2>
      {children ? (
        <p className="text-dim mt-4 max-w-[64ch] text-base leading-relaxed md:text-lg">
          {children}
        </p>
      ) : null}
    </BlurFade>
  );
}

const SECTION = "mx-auto max-w-[80rem] scroll-mt-20 px-4 py-14 md:px-6 md:py-20";

export default function Page() {
  return (
    <div id="top" className="min-h-dvh">
      <SiteHeader />

      <main id="main" className="scroll-mt-16">
        <section className="relative overflow-hidden">
          <GridPattern
            width={35}
            height={35}
            className="fill-transparent stroke-line [mask-image:radial-gradient(ellipse_70%_60%_at_60%_30%,black,transparent)]"
          />
          {/* No entrance on the headline: it is the largest paint on the page, and a
              fade would leave it invisible until the JavaScript arrives. */}
          <div className="relative mx-auto grid max-w-[80rem] gap-14 px-4 pt-12 pb-16 md:px-6 md:pt-20 md:pb-24 lg:grid-cols-[minmax(0,1fr)_auto] lg:items-center lg:gap-20">
            <div>
              <p className="bg-card shadow-card inline-flex rounded-full px-4 py-1.5 text-sm font-bold">
                <AnimatedShinyText>
                  Local · Encrypted · Windows, macOS, Linux
                </AnimatedShinyText>
              </p>
              <h1 className="mt-6 max-w-[14ch] text-[2.75rem] leading-[1.02] font-black tracking-[-0.025em] sm:text-6xl lg:text-7xl">
                Make it salted.
              </h1>
              <p className="text-dim mt-6 max-w-[56ch] text-lg leading-relaxed md:text-xl">
                Salted keeps your passwords, environment keys and backup codes in one
                encrypted file on your own computer. No account, no sync, and no
                network.
              </p>

              <div className="mt-8 flex flex-wrap items-center gap-3">
                <Button asChild>
                  <a href={LATEST_RELEASE} target="_blank" rel="noreferrer noopener">
                    Download
                  </a>
                </Button>
                <Button asChild variant="ghost">
                  <a href={REPO} target="_blank" rel="noreferrer noopener">
                    <GithubMark className="size-4" />
                    Source
                  </a>
                </Button>
              </div>

              <ul
                aria-label="What it does not need"
                className="mt-8 flex flex-wrap gap-2"
              >
                {["No account", "No cloud", "No telemetry", "MIT licensed"].map(
                  (item) => (
                    <li key={item}>
                      <Badge variant="outline">{item}</Badge>
                    </li>
                  ),
                )}
              </ul>
            </div>

            <BlurFade delay={0.1}>
              <Image
                src="/icon.svg"
                width={256}
                height={256}
                unoptimized
                priority
                alt="The Salted icon."
                className="mx-auto size-48 drop-shadow-xl lg:size-64"
              />
            </BlurFade>
          </div>
        </section>

        <div className="mx-auto max-w-[80rem] px-4 md:px-6">
          <BlurFade>
            <dl className="bg-line shadow-card grid gap-px overflow-hidden rounded-[var(--radius-panel)] sm:grid-cols-2 lg:grid-cols-4">
              {FACTS.map((fact) => (
                <div key={fact.term} className="bg-card px-5 py-4">
                  <dt className="label">{fact.term}</dt>
                  <dd className="mt-1 text-base font-bold">{fact.value}</dd>
                </div>
              ))}
            </dl>
          </BlurFade>
        </div>

        <section id="protects" className={SECTION}>
          <Heading
            eyebrow="What it protects"
            title="What is protected, and against what."
          >
            One encrypted file on your disk, and no server holding a copy. This is what
            that defends against, and what it does not.
          </Heading>

          <ul className="mt-10 grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            {PROTECTS.map((item, index) => (
              <li key={item.title}>
                <BlurFade delay={(index % 3) * 0.05} className="h-full">
                  <Card className="h-full px-6 py-6">
                    <h3 className="text-lg leading-snug font-bold">{item.title}</h3>
                    <p className="text-dim mt-2 text-[0.9375rem] leading-relaxed">
                      {item.body}
                    </p>
                  </Card>
                </BlurFade>
              </li>
            ))}
          </ul>

          <BlurFade>
            <div className="bg-card shadow-card mt-6 rounded-[var(--radius-panel)] px-6 py-6">
              <h3 className="text-lg font-bold">What it does not protect against</h3>
              <ul className="divide-line mt-3 divide-y">
                {WONT.map((item) => (
                  <li key={item} className="py-3 text-[0.9375rem] leading-relaxed">
                    {item}
                  </li>
                ))}
              </ul>
              <p className="text-dim mt-3 text-[0.9375rem] leading-relaxed">
                The full list is in SECURITY.md in the repository.
              </p>
            </div>
          </BlurFade>
        </section>

        <section id="vault" className={SECTION}>
          <Heading eyebrow="How the vault works" title="Two keys, one file.">
            A random data key encrypts your entries. Your password and, if you choose
            one, a recovery key each wrap that data key separately.
          </Heading>

          <ol className="mt-10 grid gap-4 md:grid-cols-3">
            {KEYS.map((item, index) => (
              <li key={item.step}>
                <BlurFade delay={index * 0.05} className="h-full">
                  <Card className="h-full px-6 py-6">
                    <span className="bg-primary text-primary-foreground grid size-9 place-items-center rounded-full text-[0.9375rem] font-black">
                      {item.step}
                    </span>
                    <div>
                      <h3 className="text-lg leading-snug font-bold">{item.title}</h3>
                      <p className="text-dim mt-2 text-[0.9375rem] leading-relaxed">
                        {item.body}
                      </p>
                    </div>
                  </Card>
                </BlurFade>
              </li>
            ))}
          </ol>

          <BlurFade>
            <p className="text-dim mt-6 max-w-[76ch] text-[0.9375rem] leading-relaxed">
              Wrong passwords at the prompt wait 1 second, doubling to 30, and 10 in a
              row lock the vault for 15 minutes. That stops someone at the keyboard.
              Against a copied file only the password&apos;s strength and
              Argon2id&apos;s cost stand in the way.
            </p>
          </BlurFade>
        </section>

        <section id="post-quantum" className={SECTION}>
          <Heading
            eyebrow="Post-quantum"
            title="Where it matters, and why the vault stays symmetric."
          >
            This is not a claim that anything is quantum-proof. It states where quantum
            computers change the picture.
          </Heading>

          <div className="mt-10 grid gap-4 md:grid-cols-2">
            <BlurFade className="h-full">
              <Card className="h-full px-6 py-6">
                <h3 className="text-lg leading-snug font-bold">
                  The vault: symmetric, 256-bit keys
                </h3>
                <p className="text-dim mt-2 text-[0.9375rem] leading-relaxed">
                  A quantum computer running Grover&apos;s algorithm weakens a 256-bit
                  key to about 128-bit strength, which is not breakable. Nothing leaves
                  the computer through public-key encryption: there is no sync, sharing
                  or key exchange. So there is nothing for someone to record today and
                  decrypt later. A backup you copy to a cloud folder is protected by
                  your password&apos;s strength, not by any public-key scheme. The
                  algorithms are from NSA&apos;s CNSA 2.0 suite (AES-256, SHA-512,
                  ML-DSA-87); the code is not a FIPS 140-3 validated module.
                </p>
              </Card>
            </BlurFade>
            <BlurFade delay={0.05} className="h-full">
              <Card className="h-full px-6 py-6">
                <h3 className="text-lg leading-snug font-bold">
                  Release signing: Ed25519 and ML-DSA-87
                </h3>
                <p className="text-dim mt-2 text-[0.9375rem] leading-relaxed">
                  The one public-key operation is signing releases. Each release&apos;s
                  SHA512SUMS.txt is signed with both Ed25519 and ML-DSA-87 (FIPS 204),
                  and both must verify. Ed25519 holds if the young ML-DSA code has a
                  flaw. ML-DSA holds against a quantum forger. The ML-DSA crate states
                  it has never been independently audited, which is why it is used only
                  alongside Ed25519.
                </p>
              </Card>
            </BlurFade>
          </div>
        </section>

        <section id="get" className={SECTION}>
          <Heading eyebrow="Platforms and downloads" title="One file per system.">
            Download your system&apos;s file and SHA512SUMS.txt from the same release.
            Nothing is written outside your own user folder.
          </Heading>

          <ul className="mt-10 grid gap-4 md:grid-cols-3">
            {PLATFORMS.map((item, index) => (
              <li key={item.name}>
                <BlurFade delay={index * 0.05} className="h-full">
                  <Card className="h-full px-6 py-6">
                    <h3 className="text-lg leading-snug font-bold">{item.name}</h3>
                    <p className="text-dim mt-2 text-[0.9375rem] leading-relaxed">
                      {item.file}
                    </p>
                  </Card>
                </BlurFade>
              </li>
            ))}
          </ul>

          <BlurFade>
            <div className="mt-10 flex flex-wrap items-center gap-3">
              <Button asChild>
                <a href={LATEST_RELEASE} target="_blank" rel="noreferrer noopener">
                  Download the latest release
                  <ArrowRight aria-hidden className="size-4" />
                </a>
              </Button>
            </div>
          </BlurFade>
        </section>

        <section id="verify" className={SECTION}>
          <Heading eyebrow="Verify your download" title="Check it before you run it.">
            No build is code-signed, so your system warns on first run. These checks
            show the file is the one the release workflow built.
          </Heading>

          <div className="mt-10 grid grid-cols-[minmax(0,1fr)] gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
            <BlurFade className="h-full">
              <Card className="h-full px-6 py-6">
                <ol className="divide-line divide-y">
                  {VERIFY_STEPS.map((step, index) => (
                    <li key={step} className="flex gap-3 py-3 first:pt-0 last:pb-0">
                      <span className="text-saffron-ink w-4 shrink-0 text-[0.9375rem] font-black">
                        {index + 1}
                      </span>
                      <span className="text-dim text-[0.9375rem] leading-relaxed">
                        {step}
                      </span>
                    </li>
                  ))}
                </ol>
              </Card>
            </BlurFade>
            <BlurFade delay={0.05} className="h-full">
              <CodeBlock
                title="Check a download"
                code={VERIFY}
                caption="For a first install, the checksum and the attestation are the checks available. The in-app check needs an installed copy."
              />
            </BlurFade>
          </div>
        </section>

        <section id="faq" className={SECTION}>
          <Heading eyebrow="FAQ" title="Questions people ask." />

          <ul className="mt-10 grid gap-4 md:grid-cols-2">
            {FAQ.map((item, index) => (
              <li key={item.q}>
                <BlurFade delay={(index % 2) * 0.05} className="h-full">
                  <Card className="h-full px-6 py-6">
                    <h3 className="text-lg leading-snug font-bold">{item.q}</h3>
                    <p className="text-dim mt-2 text-[0.9375rem] leading-relaxed">
                      {item.a}
                    </p>
                  </Card>
                </BlurFade>
              </li>
            ))}
          </ul>
        </section>
      </main>

      <SiteFooter />
    </div>
  );
}

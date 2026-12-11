# assets/demo.tape — records the README demo into assets/demo.gif.
#
#   vhs assets/demo.tape        # run from the repository root
#
# Needs cargo, jq, and a whole-sentence n-gram model reachable by the engine
# (HIME_SENTENCE_MODEL, ~/.config/hime/sentence-ngram.hng, or data/sentence-ngram.hng);
# without one, the three scenes lose their sentence candidates.
#
# VHS tape strings take no escapes, so the "\n" below is typed literally — which
# is what printf wants. Candidate numbering is left out for the same reason:
# jq cannot emit "\(...)" without double quotes inside a tape string.

Output "assets/demo.gif"

Require cargo
Require jq

Set Shell "bash"
Set FontSize 15
Set Width 1280
Set Height 520
Set Theme "Catppuccin Mocha"
Set Padding 28
Set Framerate 20
Set TypingSpeed 6ms

# One sentence, three schemes, three keystroke counts.
Hide
Type "PS1='$ '"
Enter
Type "clear"
Enter
Show

Type "printf 'woxiangqubeijingkandianying\n' | cargo run -q --release -p hime-cli -- --pinyin 2>/dev/null | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'"
Enter
Sleep 2s

Type "printf 'woxlqvbwjkkjdmyk\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'"
Enter
Sleep 2s

Type "printf 'wjxvgkownllcfzfuc\n' | cargo run -q --release -p hime-cli -- --sentence 2>/dev/null | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'"
Enter
Sleep 2s

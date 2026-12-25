#!/bin/bash
# Tries the installed app like somebody who has just installed it. Runs as a normal user, in a folder
# with the test program. Usage: new-user.sh documents|packages|window
set -euo pipefail
app=$(readlink -f "$(command -v rustytex)")
# The tests use the same TeX as the app.
own=$(dirname "$app")/resources/TinyTeX/bin/x86_64-linux
if [ -d "$own" ]; then
  export TEXBIN=$own
  [ ! -w "$own" ] || { echo 'TeX should belong to the system'; exit 1; }
fi

case $1 in
documents)
  rustytex --version
  # Libraries that the app only loads when it runs. The package has to name them itself.
  missing=0
  # Read once: with pipefail, grep -q would end ldconfig early and count that as a failure.
  libraries=$(/sbin/ldconfig -p)
  for name in $(grep -aoE 'lib[A-Za-z0-9_-]+\.so' "$app" | sort -u); do
    grep -qF "$name" <<< "$libraries" || { echo "$name is not there"; missing=1; }
  done
  [ $missing = 0 ]
  ./rustytex-* compile::
  ;;
packages)
  ./rustytex-* --ignored installs --nocapture
  ;;
window)
  # On a screen that is only in memory. The PDF of the document shows that everything works.
  folder=$HOME/Documents/Rapport
  mkdir -p "$folder"
  printf '%s\n' '\documentclass{article}' '\usepackage[french]{babel}' '\begin{document}' '\section{Été}' \
    'Bonjour à tous.' '\end{document}' > "$folder/main.tex"
  export LANG=fr_FR.UTF-8 XDG_RUNTIME_DIR=$HOME
  xvfb-run -a -s '-screen 0 1380x880x24' bash -euc '
    rustytex "$1/main.tex" &
    app=$!
    for i in $(seq 120); do
      kill -0 $app || { echo "The app has ended"; exit 1; }
      ! compgen -G "$HOME/.local/share/rustyteX/builds/*/last.pdf" > /dev/null || break
      sleep 0.5
    done
    sleep 3
    import -window root window.png
    kill $app
  ' - "$folder"
  ls -l "$HOME"/.local/share/rustyteX/builds/*/last.pdf
  ;;
esac

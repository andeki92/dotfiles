# zsh-defer (plugins/zsh-defer-sub, a git submodule) queues the lazy/ files
# and their tasks until after the first prompt.
#
# Without it (a clone without --recurse-submodules, before
# scripts/bootstrap.sh has run), a stand-in runs each task straight away:
# startup is slower, but completion, kubectl completion and the update check
# still load, instead of every lazy file failing with "command not found".
if [[ -r "$XDG_CONFIG_HOME/zsh/plugins/zsh-defer-sub/zsh-defer.plugin.zsh" ]]; then
  source "$XDG_CONFIG_HOME/zsh/plugins/zsh-defer-sub/zsh-defer.plugin.zsh"
else
  print -u2 "zsh-defer is missing: run scripts/bootstrap.sh, or 'git submodule update --init' in the dotfiles repo. Loading everything now instead."
  # zsh-defer [{+|-}12dmshpr] [-t duration] [-c command] [command [arg]...]:
  # drop the options, then run -c's command or the command given.
  zsh-defer() {
    local cmd=""
    while [[ "$1" == [-+]?* ]]; do
      case "$1" in
        -c) cmd="$2"; shift 2 ;;
        -t) shift 2 ;;
        *) shift ;;
      esac
    done
    if [[ -n "$cmd" ]]; then eval "$cmd"; elif (( $# )); then "$@"; fi
  }
fi

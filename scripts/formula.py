"""Generate a source formula for a published GitHub tag."""
import argparse
import re

parser = argparse.ArgumentParser()
parser.add_argument("repo", help="GitHub owner/repo")
parser.add_argument("version", help="Version without the v prefix")
parser.add_argument("sha256", help="SHA-256 of the GitHub source tarball")
args = parser.parse_args()
if not (re.fullmatch(r"[\w.-]+/[\w.-]+", args.repo)
        and re.fullmatch(r"\d+\.\d+\.\d+", args.version)
        and re.fullmatch("[0-9a-f]{64}", args.sha256)):
    parser.error("Invalid repository, release version, or SHA-256")
print(f'''class Woodbin < Formula
  desc "Review and recover Git worktrees and local branches"
  homepage "https://github.com/{args.repo}"
  url "https://github.com/{args.repo}/archive/refs/tags/v{args.version}.tar.gz"
  sha256 "{args.sha256}"
  license "MIT"

  depends_on "rust" => :build
  depends_on "git"
  uses_from_macos "lsof"

  def install
    system "cargo", "install", *std_cargo_args
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/wb --version")
  end
end''')

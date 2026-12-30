# Run with ruby .github/test_ci.rb. No requests or runner minutes.
require "json"
require "open3"
require "tmpdir"
require "yaml"

ci = YAML.load_file(File.join(__dir__, "workflows/ci.yml"))
contributors = YAML.load_file(File.join(__dir__, "workflows/contributors.yml"))
raise unless contributors.fetch(true).keys.sort == %w[schedule workflow_dispatch]
raise unless contributors[true]["schedule"] == [{"cron" => "23 4 * * *"}]
raise unless ci.fetch(true).keys.sort == %w[pull_request schedule workflow_dispatch]
raise unless ci[true]["schedule"] == [{"cron" => "0 7 * * *"}]

# A release with only Windows and Apple Silicon assets must not replace Arch's package.
aur = YAML.load_file(File.join(__dir__, "workflows/aur.yml")).fetch("jobs").fetch("aur").fetch("if")
raise unless aur.include?("github.event_name == 'workflow_dispatch' ||")
raise unless aur.include?("contains(format('{0}|', join(github.event.release.assets.*.name, '|')), '.AppImage|')")
raise unless aur.include?("!github.event.release.prerelease")

jobs = ci.fetch("jobs")
mac = ci.fetch(true).fetch("workflow_dispatch").fetch("inputs").fetch("alternate_mac")
raise unless mac.fetch("type") == "boolean" && mac.fetch("default") == false
raise unless jobs.fetch("check").fetch("runs-on") == "${{ inputs.alternate_mac && 'macos-26' || 'macos-15' }}"
gate = jobs.fetch("gate").fetch("steps").first.fetch("run")
%w[check windows-build linux-build web-panel android-build].each do |job|
  raise job unless jobs[job]["needs"] == "gate" && jobs[job]["if"] == "needs.gate.outputs.full == 'true'"
end
mock = <<~'SH'
  gh() {
    case "$*" in
      run*) echo "$LAST" ;;
      *files*) echo "$PAGES" ;;
      *) echo "$CURRENT" ;;
    esac
  }
SH
def check(script, full, paths = [], options = {})
  rows = paths.map { |f| f.is_a?(Hash) ? f : {filename: f} }
  env = { "GITHUB_EVENT_NAME" => "pull_request", "GITHUB_SHA" => "abc", "PR" => "1",
          "HEAD_SHA" => "abc", "CURRENT" => "abc", "COUNT" => rows.length.to_s,
          "GITHUB_REPOSITORY" => "test/repo", "PAGES" => JSON.generate(rows.map { |r| [r] }),
          "GITHUB_OUTPUT" => "result" }.merge(options)
  Dir.mktmpdir do |dir|
    out, status = Open3.capture2e(env, "bash", "-eo", "pipefail", "-c", script, chdir: dir)
    raise "#{env} #{out}" unless status.success? && File.read("#{dir}/result").strip == "full=#{full}"
  end
end
script = mock + gate
check(script, false, %w[docs/image.png site/style.css README.md])
check(script, true, %w[README.md src/app.rs])
check(script, true, %w[skills/demo.md])
check(script, true, [{filename: "docs/file.md", previous_filename: "src/app.rs"}])
check(script, true, ["README.md"], "COUNT" => "2")
check(script, true, ["README.md"], "CURRENT" => "new")
check(script, true, ["README.md"], "PAGES" => "[]")
check(script, false, [], "GITHUB_EVENT_NAME" => "schedule", "LAST" => "abc")
check(script, true, [], "GITHUB_EVENT_NAME" => "schedule", "LAST" => "other")
check(script, true, [], "GITHUB_EVENT_NAME" => "workflow_dispatch")
puts "Quiet CI gate OK"

# Package selection never disables the test jobs or changes ordinary PR and nightly checks.
input = ci[true].fetch("workflow_dispatch").fetch("inputs").fetch("all_platforms")
raise unless input["type"] == "boolean" && input["default"] == false
scope = jobs["gate"]["steps"].find { |s| s["id"] == "platforms" }.fetch("run")
def packages(script, releases, expected, overrides = {})
  rows = releases.map.with_index do |v, i|
    next v if v.is_a?(Hash)
    names = {"full" => %w[q-macos-x86_64.dmg q.AppImage], "intel" => %w[q-macos-x86_64.dmg]}.fetch(v, [])
    {tag_name: "v0.2.#{18-i}", draft: false, prerelease: false, published_at: 18-i, assets: names.map { |name| {name: name} }}
  end
  env = {"GITHUB_EVENT_NAME" => "workflow_dispatch", "GITHUB_REF" => "refs/heads/release/0.2.19",
         "ALL_PLATFORMS" => "false", "ROWS" => JSON.generate(rows.reverse), "GITHUB_OUTPUT" => "result"}.merge(overrides)
  Dir.mktmpdir do |dir|
    log, result = Open3.capture2e(env, "bash", "-c", "gh() { echo \"$ROWS\"; }\n" + script, chdir: dir)
    raise log unless result.success? && File.read("#{dir}/result").strip == "packages=#{expected}"
  end
end
packages(scope, %w[full full], "desktop")
packages(scope, %w[desktop full], "desktop")
packages(scope, %w[desktop desktop full], "full")
packages(scope, %w[desktop intel full], "full")
packages(scope, %w[full full], "full", "ALL_PLATFORMS" => "true")
packages(scope, %w[full full], "full", "GITHUB_REF" => "refs/heads/main")
%w[pull_request schedule].each { |event| packages(scope, %w[full full], "full", "GITHUB_EVENT_NAME" => event) }
packages(scope, %w[full desktop desktop], "full", "GITHUB_REF" => "refs/heads/release/0.2.18")
packages(scope, [{draft: true}, {prerelease: true}, "desktop", "full"], "desktop")
packages(scope, [], "full")
steps = jobs.values.flat_map { |job| job["steps"] }.to_h { |s| [s["name"], s] }
["Cross-compile and package Intel", "Test Intel update validation under Rosetta", "Verify Linux package",
 "Build and inspect AppImage", "Upload Linux packages", "Upload Linux debug symbols", "Build and install .deb",
 "Upload .deb", "Rust library", "APK", "Upload APK"].each do |name|
  raise name unless steps.fetch(name)["if"] == "needs.gate.outputs.packages == 'full'"
end
["Package Apple Silicon", "Release self-test of selected packages", "Release self-test of the installer",
 "Clippy (Android)", "Clippy (iOS simulator)", "Tests, bundled guides and clippy"].each do |name|
  raise name if steps.fetch(name)["if"]
end
{"desktop" => %w[arm64], "full" => %w[arm64 x86_64]}.each do |mode, arches|
  shell = steps.fetch("Release self-test of selected packages").fetch("run").gsub('${{ needs.gate.outputs.packages }}', mode)
  stub = "function scripts/self-test-macos.sh { echo \"$2\"; }\n"
  log, status = Open3.capture2e("bash", "-e", "-c", stub + shell)
  raise log unless status.success? && log.lines.map(&:strip) == arches.map { |arch| "self-test/macos-#{arch}" }
end
puts "Quiet release platforms OK"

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

# Exercise the actual release selector, including a PR targeting a release branch.
inputs = ci[true].fetch("workflow_dispatch").fetch("inputs")
packages = jobs.fetch("gate").fetch("steps").find { |s| s["id"] == "packages" }
%w[all_platforms intel_mac linux android_apk].each do |key|
  raise key unless inputs[key].values_at("type", "default") == ["boolean", false]
end
%w[packages release intel linux android].each do |key|
  raise key unless jobs["gate"]["outputs"][key] == "${{ steps.packages.outputs.#{key} }}"
end
def package_flags(step, event, ref, enabled)
  env = { "GITHUB_EVENT_NAME" => event, "GITHUB_REF" => "refs/#{ref}", "GITHUB_OUTPUT" => "result" }
  step.fetch("env").each do |key, expression|
    input = expression.match(/inputs\.(\w+)/)[1]
    env[key] = enabled.include?(input).to_s
  end
  Dir.mktmpdir do |dir|
    File.write("#{dir}/result", "")
    out, status = Open3.capture2e(env, "bash", "-euo", "pipefail", "-c", step["run"], chdir: dir)
    raise out unless status.success?
    lines = File.readlines("#{dir}/result", chomp: true)
    if event == "workflow_dispatch" && ref.start_with?("heads/release/")
      scope = enabled.include?("all_platforms") ? "full" : enabled.empty? ? "desktop" : "custom"
      raise out unless lines.include?("packages=#{scope}") && out.include?("packages=#{scope}")
    else
      raise out unless lines.empty?
    end
    lines.grep(/=true$/).map { |line| line.split("=").first }.sort
  end
end
release = "heads/release/0.2.20"
all = %w[intel_mac linux android_apk]
[["pull_request", "pull/42/merge"], ["pull_request", release], ["schedule", "heads/main"],
 ["workflow_dispatch", "heads/main"], ["workflow_dispatch", "tags/release/0.2.20"]].each do |event, ref|
  raise ref unless package_flags(packages, event, ref, all).empty?
end
{ ["all_platforms"] => %w[android intel linux release], [] => %w[release], ["intel_mac"] => %w[intel release], ["linux"] => %w[linux release],
  ["android_apk"] => %w[android release], all => %w[android intel linux release] }.each do |enabled, expected|
  raise enabled.inspect unless package_flags(packages, "workflow_dispatch", release, enabled) == expected
end

# No unguarded distribution steps, including self-tests and artifact uploads.
steps = jobs.values.flat_map { |job| job["steps"] }
steps.each do |step|
  run = step["run"].to_s
  artifact = step.dig("with", "name").to_s
  if run.include?("scripts/package-windows.ps1")
    raise unless run.include?('innosetup-7.1.1-x64.exe') && run.include?('Get-FileHash $inno')
    raise unless run.index("needs.gate.outputs.release") < run.index("Invoke-WebRequest") && run.index("Get-FileHash") < run.index("Start-Process")
    raise unless run.include?('scripts/package-windows.ps1 -Iscc "$env:RUNNER_TEMP/inno7/ISCC.exe"')
    raise unless step["env"]["QUIET_GOOGLE_DESKTOP_SECRET"].include?("needs.gate.outputs.release == 'true'")
    raise unless step["env"]["QUIET_COMMIT"] == '${{ github.sha }}'
    raise unless run.index("scripts/check.py --full") < run.index("needs.gate.outputs.release")
    next
  end
  next unless step["uses"].to_s.start_with?("actions/upload-artifact") ||
    run.match?(/scripts\/(release|self-test|package-)|rosetta|apple-darwin|assembleDebug|build-rust.sh|web\/build.sh|--profile dist/)
  condition = case "#{run} #{artifact}"
              when /macos-perf-binary|--profile dist/ then "github.event_name == 'schedule'"
              when /apple-darwin|rosetta/ then "needs.gate.outputs.intel == 'true'"
              when /linux-|package-(linux|appimage|deb)/ then "needs.gate.outputs.linux == 'true'"
              when /assembleDebug|build-rust.sh|android-arm64/ then "needs.gate.outputs.android == 'true'"
              else "needs.gate.outputs.release == 'true'"
              end
  condition = "always() && #{condition}" if artifact.start_with?("self-test-")
  raise step["name"] unless step["if"] == condition
end
%w[check windows-build linux-build].each do |job|
  raise job unless jobs[job]["steps"].any? { |s| !s["if"] && s["run"].to_s.match?(%r{scripts/check\.(sh|py) --full}) }
end
raise unless steps.any? { |s| s["run"].to_s.include?("compileDebugKotlin") && s["if"] == "needs.gate.outputs.android != 'true'" }
raise unless steps.any? { |s| s["run"].to_s.include?("quiet_web_parts") && s["if"] == "needs.gate.outputs.release != 'true'" }
puts "Quiet packaging matrix OK"

mod common;

use common::TempProject;
use zignite::project::{parse_project, parse_zig_steps, ProjectError, ProjectKind};

fn command(project: &zignite::project::Project, name: &str) -> String {
    project
        .commands
        .iter()
        .find(|command| command.name == name)
        .map(|command| command.command.clone())
        .unwrap_or_else(|| panic!("missing command {name}"))
}

#[test]
fn parses_cmake_target_with_quoted_comment_awareness() {
    let root = TempProject::new("cmake");
    root.write(
        "CMakeLists.txt",
        "set(note \"# add_executable(fake src/fake.cpp)\")\n# add_executable(comment src/comment.cpp)\nadd_executable(real src/main.cpp)\n",
    );
    let source = root.write("src/main.cpp", "int main() { return 0; }\n");

    let project = parse_project(ProjectKind::CMake, root.path(), Some(&source))
        .expect("cmake project parses");
    assert_eq!(
        command(&project, "build"),
        "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=1 && cmake --build build --target real"
    );
    assert!(project.commands.iter().all(|item| item.name != "fake"));
    assert!(project.commands.iter().all(|item| item.name != "comment"));
}

#[test]
fn parses_meson_target() {
    let root = TempProject::new("meson");
    let build = root.write(
        "meson.build",
        "project('demo', 'cpp')\nexecutable('demo-app', 'src/main.cpp')\n",
    );
    let source = root.write("src/main.cpp", "int main() { return 0; }\n");
    let project =
        parse_project(ProjectKind::Meson, &build, Some(&source)).expect("meson project parses");
    assert_eq!(
        command(&project, "build"),
        "meson setup build && meson compile -C build --target demo-app"
    );
    assert_eq!(
        command(&project, "run"),
        "meson setup build && meson compile -C build --target demo-app && ./build/demo-app"
    );
}

#[test]
fn cmake_uses_the_source_matching_target_and_discovered_build_directory() {
    let root = TempProject::new("cmake-target-selection");
    root.write(
        "CMakeLists.txt",
        "project(demo)\nadd_executable(first src/first.cpp)\nadd_library(shared src/shared.cpp)\nadd_executable(second src/second.cpp)\n",
    );
    root.write("build-release/CMakeCache.txt", "");
    let source = root.write("src/second.cpp", "int main() { return 0; }\n");

    let project = parse_project(ProjectKind::CMake, root.path(), Some(&source))
        .expect("CMake project parses");
    assert_eq!(
        command(&project, "build"),
        "cmake --build build-release --target second"
    );
    assert_eq!(
        command(&project, "run"),
        "cmake --build build-release --target second && ./build-release/second"
    );
    assert_eq!(
        command(&project, "build-first"),
        "cmake --build build-release --target first"
    );
    assert!(project
        .commands
        .iter()
        .all(|item| item.name != "run-shared"));
}

#[test]
fn meson_uses_the_source_matching_target_and_discovered_build_directory() {
    let root = TempProject::new("meson-target-selection");
    root.write(
        "meson.build",
        "project('demo', 'cpp')\nexecutable('first', 'src/first.cpp')\nlibrary('shared', 'src/shared.cpp')\nexecutable('second', 'src/second.cpp')\n",
    );
    root.write("build-custom/build.ninja", "");
    let source = root.write("src/second.cpp", "int main() { return 0; }\n");

    let project = parse_project(ProjectKind::Meson, root.path(), Some(&source))
        .expect("Meson project parses");
    assert_eq!(
        command(&project, "build"),
        "meson compile -C build-custom --target second"
    );
    assert_eq!(
        command(&project, "run"),
        "meson compile -C build-custom --target second && ./build-custom/second"
    );
    assert!(project
        .commands
        .iter()
        .all(|item| item.name != "run-shared"));
}

#[test]
fn meson_discovers_shared_and_static_library_targets() {
    let root = TempProject::new("meson-library-kinds");
    let build = root.write(
        "meson.build",
        "project('demo', 'cpp')\nshared_library('shared', 'src/shared.cpp')\nstatic_library('static', 'src/static.cpp')\nboth_libraries('both', 'src/both.cpp')\n",
    );
    let source = root.write("src/shared.cpp", "int shared() { return 1; }\n");
    let project =
        parse_project(ProjectKind::Meson, &build, Some(&source)).expect("Meson project parses");

    for name in ["shared", "static", "both"] {
        assert!(project
            .commands
            .iter()
            .any(|item| item.name == format!("build-{name}")));
    }
    assert!(project
        .commands
        .iter()
        .all(|item| item.name != "run-shared"));
    assert!(project.commands.iter().all(|item| item.name != "run"));
}

#[test]
fn cmake_parser_preserves_unicode_before_and_inside_targets() {
    let root = TempProject::new("cmake-unicode");
    root.write(
        "CMakeLists.txt",
        "project(\"café\") # naïve comment\nadd_executable(café-app src/café.cpp)\n",
    );
    let source = root.write("src/café.cpp", "int main() { return 0; }\n");

    let project = parse_project(ProjectKind::CMake, root.path(), Some(&source))
        .expect("Unicode CMake project parses");
    assert!(command(&project, "build").contains("café-app"));
    assert!(command(&project, "build-café-app").contains("café-app"));
}

#[test]
fn cmake_resolves_project_name_and_case_insensitive_commands() {
    let root = TempProject::new("cmake-project-name-case");
    root.write(
        "CMakeLists.txt",
        "project(demo)\nadd_executable(${PROJECT_NAME} src/main.cpp)\nADD_EXECUTABLE(upper src/upper.cpp)\n",
    );
    let source = root.write("src/upper.cpp", "int main() { return 0; }\n");

    let project = parse_project(ProjectKind::CMake, root.path(), Some(&source))
        .expect("CMake project parses");

    assert!(project
        .commands
        .iter()
        .any(|item| item.name == "build-demo"));
    assert!(project.commands.iter().any(|item| item.name == "run-demo"));
    assert_eq!(
        command(&project, "build"),
        "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=1 && cmake --build build --target upper"
    );
    assert!(project
        .commands
        .iter()
        .any(|item| item.name == "build-upper"));
}

#[test]
fn cmake_bracket_comments_do_not_create_targets() {
    let root = TempProject::new("cmake-bracket-comment");
    root.write(
        "CMakeLists.txt",
        "#[[\nadd_executable(fake src/fake.cpp)\n]]\nadd_executable(real src/main.cpp)\n",
    );
    let source = root.write("src/main.cpp", "int main() { return 0; }\n");

    let project = parse_project(ProjectKind::CMake, root.path(), Some(&source))
        .expect("CMake project parses");

    assert!(project
        .commands
        .iter()
        .any(|item| item.name == "build-real"));
    assert!(project
        .commands
        .iter()
        .all(|item| item.name != "build-fake"));
}

#[test]
fn cmake_bracket_arguments_preserve_hashes_in_source_paths() {
    let root = TempProject::new("cmake-bracket-hash-path");
    root.write(
        "CMakeLists.txt",
        "project(demo)\nadd_executable(generated [[src/name#generated.cpp]])\n",
    );
    let source = root.write("src/name#generated.cpp", "int main() { return 0; }\n");

    let project = parse_project(ProjectKind::CMake, root.path(), Some(&source))
        .expect("CMake project with a bracket-quoted hash path parses");

    assert_eq!(
        command(&project, "build"),
        "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=1 && cmake --build build --target generated"
    );
    assert_eq!(
        command(&project, "run"),
        "cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=1 && cmake --build build --target generated && ./build/generated"
    );
}

#[test]
fn parses_bazel_nested_build_targets_without_comment_injection() {
    let root = TempProject::new("bazel");
    root.write(
        "MODULE.bazel",
        "bazel_dep(name = \"rules_cc\", version = \"0.0.9\")\n",
    );
    root.write(
        "app/BUILD.bazel",
        "cc_binary(name = \"main\", srcs = [\"main.cc\"])\n\ncc_test(name = \"main_test\", srcs = [\"main_test.cc\"])\n",
    );
    let source = root.write("app/main.cc", "int main() { return 0; }\n");
    root.write("app/main_test.cc", "int main() { return 0; }\n");
    let project =
        parse_project(ProjectKind::Bazel, &source, Some(&source)).expect("bazel project parses");
    assert_eq!(command(&project, "build-main"), "bazel build //app:main");
    assert_eq!(
        command(&project, "test-main_test"),
        "bazel test //app:main_test"
    );
}

#[test]
fn parses_bazel_compact_named_attributes() {
    let root = TempProject::new("bazel-compact-attrs");
    root.write("MODULE.bazel", "module(name = \"demo\")\n");
    let source = root.write(
        "BUILD.bazel",
        "cc_binary(name=\"app\", srcs=[\"main.cc\"])\n",
    );
    let project =
        parse_project(ProjectKind::Bazel, &source, Some(&source)).expect("Bazel project parses");

    assert_eq!(command(&project, "build-app"), "bazel build //:app");
    assert!(project
        .commands
        .iter()
        .all(|item| item.name != "build-name=app"));
}

#[test]
fn parses_maven_and_gradle_project_commands() {
    let maven_root = TempProject::new("maven");
    let pom = maven_root.write(
        "pom.xml",
        "<project><modelVersion>4.0.0</modelVersion><groupId>com.example</groupId><artifactId>demo</artifactId><version>1.0.0</version><build><plugins><plugin><groupId>org.springframework.boot</groupId><artifactId>spring-boot-maven-plugin</artifactId></plugin></plugins></build></project>",
    );
    let maven = parse_project(ProjectKind::Maven, &pom, None).expect("maven project parses");
    assert_eq!(command(&maven, "build"), "mvn compile");
    assert_eq!(command(&maven, "run"), "mvn spring-boot:run");

    let gradle_root = TempProject::new("gradle");
    let build = gradle_root.write(
        "build.gradle.kts",
        "plugins { id(\"application\"); id(\"org.springframework.boot\") version \"3.5.0\" }\n",
    );
    gradle_root.write("gradlew", "#!/bin/sh\n");
    let gradle = parse_project(ProjectKind::Gradle, &build, None).expect("gradle project parses");
    assert_eq!(command(&gradle, "build"), "./gradlew build");
    assert_eq!(command(&gradle, "bootRun"), "./gradlew bootRun");
}

#[test]
fn gradle_comments_inside_strings_and_unicode_tasks_are_preserved() {
    let root = TempProject::new("gradle-comments-strings");
    let build = root.write(
        "build.gradle",
        "plugins { id 'application' }\nfilesMatching('**/*.class') { println 'café' }\ntasks.register('héllo') { doLast { println 'ok' } }\n",
    );
    let project = parse_project(ProjectKind::Gradle, &build, None).expect("Gradle project parses");

    assert_eq!(command(&project, "run"), "gradle run");
    assert_eq!(command(&project, "héllo"), "gradle héllo");
}

#[test]
fn parses_zig_steps_without_making_zig_a_backend_dependency() {
    let steps =
        parse_zig_steps("install (default) Copy artifacts\nrun Run app\nbench-fast Fast bench\n");
    assert_eq!(steps, vec!["install", "run", "bench-fast"]);
}

#[test]
fn malformed_complex_project_files_return_structured_errors() {
    let root = TempProject::new("invalid-complex");
    root.write("pom.xml", "<project>");

    assert!(matches!(
        parse_project(ProjectKind::Maven, root.path(), None),
        Err(ProjectError::InvalidFile { .. })
    ));
}

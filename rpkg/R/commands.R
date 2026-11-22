# One function per command (requirements chapter 5). Each returns the command's result
# invisibly; the messages come from the binary. `project` is the CLI's `--project`: the
# project that contains that directory.

current_r_minor <- function() {
  paste(R.version$major, strsplit(R.version$minor, ".", fixed = TRUE)[[1L]][[1L]], sep = ".")
}

project_arg <- function(project) {
  check_str(project, "project")
  c("--project", path.expand(project))
}

check_str <- function(x, arg) {
  if (!is.character(x) || length(x) != 1L || is.na(x) || !nzchar(x)) {
    stop("`", arg, "` must be a non-empty string.", call. = FALSE)
  }
}

check_strs <- function(x, arg) {
  if (!is.character(x) || anyNA(x) || any(!nzchar(x))) {
    stop("`", arg, "` must be non-empty strings.", call. = FALSE)
  }
}

status_packages_schema <- list(
  name = character(),
  version = character(),
  source = character(),
  snapshot = character(),
  declared = logical(),
  installed = character()
)

#' Create a project
#'
#' Creates `rok.toml`, `rok.lock` and the startup hook in `path`. The project uses the minor
#' version of the R that is running, and the latest snapshot date that Posit Package Manager
#' has published. If the rok binary is not installed yet, [setup()] installs it first.
#'
#' Without `path`, the project is created in the working directory, after asking (the same
#' question also covers installing the binary, the first time). Without anyone to ask, give
#' `path` or set `options(rok.yes = TRUE)`.
#'
#' In an interactive session, R then switches to the project: in Positron or RStudio, R
#' restarts (after asking if the global environment has objects), or the IDE opens the new
#' project's folder; elsewhere, you are told to start R in the project's folder. In Positron,
#' the project's R is also written to `.vscode/settings.json`, after asking.
#'
#' @param path The project directory (created if needed). By default, the working directory,
#'   after asking.
#' @param r The R version, such as `"4.6"` or `"latest"` (default: the running R).
#' @param name The project name (default: the directory name).
#' @returns The result, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' list.files(dir, all.files = TRUE, no.. = TRUE)
init <- function(path = NULL, r = NULL, name = NULL) {
  if (!is.null(path)) check_str(path, "path")
  if (!is.null(r)) check_str(r, "r")
  if (!is.null(name)) check_str(name, "name")
  # Nothing is written to the working directory without asking (CRAN policy), and the first
  # init installs the binary: one question for both.
  here <- is.null(path)
  ready <- rok_available()
  plans <- c(
    if (here) {
      sprintf("create a project in %s (rok.toml, rok.lock, .Rprofile and .rok/)", getwd())
    },
    if (!ready) setup_plan()
  )
  if (length(plans)) {
    hint <- if (here) {
      "Give the directory, such as `init(\".\")`, run it in an interactive session"
    } else {
      "Run `rok::setup()` in an interactive session"
    }
    question <- paste0("rok will ", paste(plans, collapse = ", and "), ". Continue?")
    if (!consent(question, hint)) stop("Cancelled. Nothing was changed.", call. = FALSE)
  }
  if (!ready) install_engine()
  if (here) path <- "."
  if (is.null(r)) r <- current_r_minor()
  result <- rok_call(c("init", path.expand(path), opt("--r", r), opt("--name", name)))
  if (interactive() && !is.null(result$root)) switch_to_project(result$root, result$r)
  invisible(result)
}

#' Add packages
#'
#' Declares packages in `rok.toml`, then updates `rok.lock` and the project library. Accepts
#' the same forms as pak: `"fixest"` from CRAN, `"owner/repo"` and `"owner/repo@ref"` from
#' GitHub. With `repo`, the packages come from that CRAN-like repository (such as R-multiverse
#' or an r-universe), which is declared in `rok.toml` if it is not yet.
#'
#' Some packages build from source better with known environment variables (such as
#' `NOT_CRAN = "true"` for polars). Adding them is offered before anything is installed.
#'
#' @param ... Package names or GitHub repositories.
#' @param version A version constraint for one package, such as `"< 0.13"`.
#' @param latest Take the packages from the latest snapshot, keeping the project's snapshot.
#' @param repo The URL of one CRAN-like repository to take the packages from, such as
#'   `"https://community.r-multiverse.org"`. CRAN's own URL means CRAN.
#' @param project A directory of the project (default: the working directory).
#' @returns The result (the changes), invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' add("R6", project = dir)
#' add("jsonlite", version = ">= 1.8", project = dir)
#'
#' # GitHub packages, optionally at a tag, branch or commit
#' add("gaborcsardi/praise", project = dir)
#'
#' # A package from a CRAN-like repository
#' add("polars", repo = "https://community.r-multiverse.org", project = dir)
add <- function(..., version = NULL, latest = FALSE, repo = NULL, project = ".") {
  pkgs <- c(...)
  if (!length(pkgs)) stop("Give at least one package.", call. = FALSE)
  check_strs(pkgs, "...")
  if (!is.null(version)) check_str(version, "version")
  if (!is.null(repo)) {
    if (length(repo) > 1L) {
      stop("`repo` takes the URL of one repository; CRAN packages need none.", call. = FALSE)
    }
    check_str(repo, "repo")
  }
  advise_restart(rok_call(c(
    "add", pkgs, opt("--version", version), if (isTRUE(latest)) "--latest", opt("--repo", repo),
    project_arg(project)
  )))
}

#' Remove packages
#'
#' Removes packages from `rok.toml`, then updates `rok.lock` and the project library. The
#' packages stay in rok's cache.
#'
#' When rok is attached, this function masks [base::remove()]. Calls meant for it still reach
#' it: if an argument is an unquoted name (`remove(x)`), or `list`, `pos`, `envir` or
#' `inherits` is given, the call goes to the `remove()` that rok masks. To remove packages
#' whose names are in a variable, call `rok::remove(pkgs)`.
#'
#' @param ... Package names (or `"owner/repo"` for GitHub packages).
#' @param project A directory of the project (default: the working directory).
#' @returns The result (the changes), invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' add("R6", project = dir)
#' remove("R6", project = dir)
remove <- function(..., project = ".") {
  call <- sys.call()
  if (!namespaced(call) && meant_for_base_remove(substitute(...()))) {
    return(pass_through(call, parent.frame(), "remove", base::remove))
  }
  pkgs <- c(...)
  if (!length(pkgs)) stop("Give at least one package.", call. = FALSE)
  check_strs(pkgs, "...")
  advise_restart(rok_call(c("remove", pkgs, project_arg(project))))
}

#' Make the library match the lockfile
#'
#' Updates `rok.lock` first if `rok.toml` changed.
#'
#' @param locked Fail instead of updating `rok.lock` when it is out of date.
#' @inheritParams add
#' @returns The result, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' sync(project = dir)
sync <- function(locked = FALSE, project = ".") {
  advise_restart(rok_call(c("sync", if (isTRUE(locked)) "--locked", project_arg(project))))
}

#' Update packages
#'
#' Without packages, moves the project's snapshot date to the latest one (or `to`) and
#' resolves again. With packages, updates only those (and what they need) from the latest
#' snapshot, keeping the project's date.
#'
#' When rok is attached, this function masks [stats::update()]. Calls meant for it still
#' reach it: if the first argument is not a character vector (a fitted model or a formula,
#' as in `update(fit, . ~ . + x)`), the call goes to the `update()` that rok masks, as if rok
#' were not attached.
#'
#' @param ... Packages to update (default: all).
#' @param to The snapshot date to move to.
#' @param dry_run Show what would change without changing anything.
#' @inheritParams add
#' @returns The result (the changes), invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' add("R6", project = dir)
#' update(dry_run = TRUE, project = dir)
#' update("R6", project = dir)
#'
#' # Models are still updated by stats::update()
#' fit <- lm(dist ~ speed, data = cars)
#' update(fit, . ~ . + I(speed^2))
update <- function(..., to = NULL, dry_run = FALSE, project = ".") {
  if (...length() && (!is.character(..1) || is.object(..1))) {
    return(pass_through(sys.call(), parent.frame(), "update", stats::update, first = ..1))
  }
  pkgs <- c(...)
  if (...length() && !length(pkgs)) {
    stop("No packages were given; call `update()` to update the whole project.", call. = FALSE)
  }
  if (length(pkgs)) check_strs(pkgs, "...")
  if (!is.null(to)) check_str(to, "to")
  advise_restart(rok_call(c(
    "update", pkgs, opt("--to", to), if (isTRUE(dry_run)) "--dry-run", project_arg(project)
  )))
}

#' Undo the last change
#'
#' Restores `rok.toml` and `rok.lock` as they were before the last [add()], [remove()],
#' [update()] or [pin_r()], and the library with them.
#'
#' @inheritParams add
#' @returns The result, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' add("R6", project = dir)
#' undo(project = dir)
undo <- function(project = ".") {
  advise_restart(rok_call(c("undo", project_arg(project))))
}

#' Show the project's status
#'
#' Shows what is out of sync between `rok.toml`, `rok.lock`, the library and R, without
#' using the network, and returns the details invisibly.
#'
#' @param packages List every package.
#' @inheritParams add
#' @returns A list, invisibly: `ok` (whether there is nothing to fix), `problems` (a data
#'   frame with one row per problem) and `packages` (a data frame with one row per package),
#'   among others.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' s <- status(project = dir)
#' s$ok
status <- function(packages = FALSE, project = ".") {
  res <- rok_call(c("status", if (isTRUE(packages)) "--packages", project_arg(project)))
  res$problems <- problems_df(res$problems)
  res$packages <- records_df(res$packages, schema = status_packages_schema)
  invisible(res)
}

#' Why a package is installed
#'
#' Shows the packages that need `pkg`, up to the declared ones.
#'
#' @param pkg A package name.
#' @inheritParams add
#' @returns The lines of the drawing, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' add("jsonlite", project = dir)
#' why("jsonlite", project = dir)
why <- function(pkg, project = ".") {
  check_str(pkg, "pkg")
  res <- rok_call(c("why", pkg, project_arg(project)))
  lines <- as.character(unlist(res$lines))
  if (length(lines)) cat(lines, sep = "\n")
  invisible(lines)
}

#' Show the dependency tree
#'
#' @param pkg Show only this package's dependencies (default: every declared package).
#' @param depth How many levels to show.
#' @inheritParams add
#' @returns The lines of the drawing, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' add("R6", project = dir)
#' tree(project = dir)
tree <- function(pkg = NULL, depth = NULL, project = ".") {
  if (!is.null(pkg)) check_str(pkg, "pkg")
  res <- rok_call(c("tree", pkg, opt("--depth", depth), project_arg(project)))
  lines <- as.character(unlist(res$lines))
  if (length(lines)) cat(lines, sep = "\n")
  invisible(lines)
}

#' Run a script with the project's R
#'
#' Syncs the project, then runs `file` with `Rscript` in a separate process, using the
#' project's R (or `r`) and library. If syncing needs an answer first (installing the
#' project's R, or building packages from source), it is asked here.
#'
#' @param file The script.
#' @param args Arguments passed to the script.
#' @param r The R version to use instead of the project's, such as `"4.5"`.
#' @inheritParams add
#' @returns The exit status of the script, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' script <- file.path(dir, "hello.R")
#' writeLines('cat("Hello from", R.version.string, "\\n")', script)
#' run(script, project = dir)
run <- function(file, args = character(), r = NULL, project = ".") {
  check_str(file, "file")
  if (!is.null(r)) check_str(r, "r")
  # Sync through rok_call(), which asks what needs an answer in R: the script's own run below
  # cannot (its output goes straight to the console), so it then has nothing left to ask.
  rok_call(c(project_arg(project), "run", "--prepare"))
  status <- system2(
    rok_binary(),
    quote_args(c(project_arg(project), yes_arg(), "run", opt("--r", r), path.expand(file), args))
  )
  invisible(status)
}

#' Change the project's R version
#'
#' Moves the project to another minor version of R and resolves its packages again. If some
#' packages have no binary for the new R, asks how to handle them. If the new R is not
#' installed, offers to install it.
#'
#' @param version A version such as `"4.6"`, `"4.6.1"` or `"latest"`.
#' @param strategy What to do with packages without binaries: `"move"`, `"build"`, `"date"`
#'   or `"today"` (asked if not given).
#' @inheritParams add
#' @returns The result, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' pin_r("latest", project = dir)
pin_r <- function(version, strategy = NULL, project = ".") {
  check_str(version, "version")
  if (!is.null(strategy)) check_str(strategy, "strategy")
  advise_restart(rok_call(c(
    "r", "pin", version, opt("--strategy", strategy), project_arg(project)
  )))
}

#' Install R
#'
#' Installs R without administrator rights. Without `version`, installs the version the
#' project in the working directory needs (or, outside a project, the latest release). Before
#' installing, it says which version and where it goes, and asks (without anyone to ask, set
#' `options(rok.yes = TRUE)`).
#'
#' @param version A version such as `"4.6"`, `"4.6.1"` or `"latest"`.
#' @param system Only show the commands that install R for all users (they need `sudo`).
#' @returns The result, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' # Show how to install the latest R for all users (nothing is installed)
#' install_r("latest", system = TRUE)
install_r <- function(version = NULL, system = FALSE) {
  if (!is.null(version)) check_str(version, "version")
  invisible(rok_call(c("r", "install", version, if (isTRUE(system)) "--system")))
}

# ---- functions that rok masks ----

# Whether the call names rok explicitly (`rok::remove()`), rather than finding it on the
# search path.
namespaced <- function(call) {
  f <- call[[1L]]
  is.call(f) && (identical(f[[1L]], as.name("::")) || identical(f[[1L]], as.name(":::")))
}

# Whether a call to remove() is meant for base::remove(): an unquoted name, or one of its
# own arguments. `exprs` are the unevaluated arguments.
meant_for_base_remove <- function(exprs) {
  if (!length(exprs)) return(FALSE)
  nms <- names(exprs)
  if (!is.null(nms) && any(nms %in% c("list", "pos", "envir", "inherits"))) return(TRUE)
  any(vapply(exprs, is.name, logical(1)))
}

# The function that `name` refers to when rok is not on the search path: the next one after
# package:rok (stats::update, or another package's, such as an S4 generic), or `fallback`.
masked <- function(name, fallback) {
  ours <- get(name, envir = asNamespace("rok"), inherits = FALSE)
  pos <- match("package:rok", search())
  if (is.na(pos)) {
    # When rok is not attached, avoid picking up a wrapper in .GlobalEnv.
    for (i in seq_along(search())[-1L]) {
      f <- get0(name, envir = as.environment(i), mode = "function", inherits = FALSE)
      if (!is.null(f) && !identical(f, ours)) return(f)
    }
    return(fallback)
  }
  f <- get0(name, envir = as.environment(pos + 1L), mode = "function")
  if (is.null(f) || identical(f, ours)) fallback else f
}

# Evaluates `call` again in the caller's frame `env`, with the masked function instead of
# rok's, so it behaves exactly as if rok were not attached: the arguments keep their
# expressions (functions such as update() and remove() read them with match.call()) and the
# frames are the caller's. `first`, if given, is the already evaluated first argument: an
# argument written as a call (`update(fit(), ...)`) is replaced by its value, so it is not
# evaluated twice.
pass_through <- function(call, env, name, fallback, first = NULL) {
  f <- masked(name, fallback)
  call[[1L]] <- if (identical(f, fallback)) {
    call("::", as.name(environmentName(environment(fallback))), as.name(name))
  } else {
    f
  }
  if (!is.null(first) && length(call) >= 2L) {
    args <- as.list(call)[-1L]
    nms <- if (is.null(names(args))) rep("", length(args)) else names(args)
    # The first argument that went to `...` (rok's own arguments are matched exactly).
    i <- which(!nms %in% c("to", "dry_run", "project"))[1L]
    if (!is.na(i) && is.call(args[[i]])) call[[i + 1L]] <- first
  }
  eval(call, env)
}

#' Migrate a project from renv
#'
#' Creates `rok.toml` and `rok.lock` from `renv.lock`, with exactly the same package versions
#' (CRAN versions from the snapshot dates they were current, GitHub packages at the same
#' commits). The packages to declare are the ones no other package needs and the ones the code
#' uses; you are asked before anything is written. `renv.lock` and `renv/` are left as they
#' are, and [undo()] reverts the migration.
#'
#' @param file The renv lockfile (default: `renv.lock` in the project).
#' @param unsupported What to do with packages from sources rok cannot install yet (such as
#'   Bioconductor): `"unmanaged"` keeps them as unmanaged packages, `"abort"` stops (asked if
#'   not given).
#' @inheritParams add
#' @returns The result, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("from-renv")
#' dir.create(dir)
#' writeLines(c(
#'   '{"R": {"Version": "4.6.1", "Repositories": []},',
#'   ' "Packages": {"R6": {"Package": "R6", "Version": "2.6.1", "Source": "Repository"}}}'
#' ), file.path(dir, "renv.lock"))
#' import_renv(project = dir)
import_renv <- function(file = NULL, unsupported = NULL, project = ".") {
  if (!is.null(file)) check_str(file, "file")
  if (!is.null(unsupported)) check_str(unsupported, "unsupported")
  invisible(rok_call(c(
    project_arg(project), "import", "renv",
    opt("--file", if (!is.null(file)) path.expand(file)),
    opt("--unsupported", unsupported)
  )))
}

#' Write renv.lock from rok.lock
#'
#' Writes a minimal `renv.lock` (without `Hash`) that `renv::restore()` can use: each package
#' names the dated Posit Package Manager snapshot it comes from, and GitHub packages their
#' commit. Unmanaged packages are left out. To write it every time `rok.lock` changes, add
#' `[export]` with `renv = true` to `rok.toml`.
#'
#' @param path Where to write it (default: `renv.lock` in the project, after asking if it
#'   exists).
#' @inheritParams add
#' @returns The result, invisibly.
#' @export
#' @examplesIf interactive() && rok_available()
#' dir <- tempfile("my-analysis")
#' init(dir)
#' add("R6", project = dir)
#' export_renv(file.path(tempdir(), "renv.lock"), project = dir)
export_renv <- function(path = NULL, project = ".") {
  if (!is.null(path)) check_str(path, "path")
  invisible(rok_call(c(
    project_arg(project), "export", "renv",
    opt("--output", if (!is.null(path)) path.expand(path))
  )))
}

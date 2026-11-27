# Return results for recoverable library failures

Standard library operations return `Result` for expected failures, such as opening a file that is missing. This lets the script handle the failure and decide whether it can continue.

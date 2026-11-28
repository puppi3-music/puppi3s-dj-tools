/* Reference BLAS/LAPACK with the algorithms crates/ml/src/lbfgsb.rs uses (unit strides; upper triangles only), linked
   with scipy 1.17.1's own __lbfgsb.c by dsp/lbfgsb_ref/build.py: the Rust port must match that build bit for bit. */
#include <math.h>
double ddot_(int* n, double* x, int* incx, double* y, int* incy) {
    double s = 0.0; for (int i = 0; i < *n; i++) s = fma(x[i*(*incx)], y[i*(*incy)], s); return s; }
double dnrm2_(int* n, double* x, int* incx) { return sqrt(ddot_(n, x, incx, x, incx)); }
void daxpy_(int* n, double* a, double* x, int* incx, double* y, int* incy) {
    for (int i = 0; i < *n; i++) y[i*(*incy)] = fma(*a, x[i*(*incx)], y[i*(*incy)]); }
void dscal_(int* n, double* a, double* x, int* incx) { for (int i = 0; i < *n; i++) x[i*(*incx)] *= *a; }
void dcopy_(int* n, double* x, int* incx, double* y, int* incy) { for (int i = 0; i < *n; i++) y[i*(*incy)] = x[i*(*incx)]; }
void dpotrf_(char* uplo, int* np, double* a, int* lda, int* info) {
    int n = *np, L = *lda; *info = 0;
    for (int j = 0; j < n; j++) {
        double s = 0.0; for (int k = 0; k < j; k++) s = fma(a[k+L*j], a[k+L*j], s);
        double ajj = a[j+L*j] - s;
        if (ajj <= 0.0 || isnan(ajj)) { a[j+L*j] = ajj; *info = j+1; return; }
        ajj = sqrt(ajj); a[j+L*j] = ajj; double r = 1.0/ajj;
        for (int c = j+1; c < n; c++) { double t = 0.0; for (int k = 0; k < j; k++) t = fma(a[k+L*c], a[k+L*j], t);
            a[j+L*c] = (a[j+L*c] - t) * r; } } }
void dtrtrs_(char* uplo, char* trans, char* diag, int* np, int* nrhs, double* a, int* lda, double* b, int* ldb, int* info) {
    int n = *np, L = *lda, B = *ldb; *info = 0;
    for (int i = 0; i < n; i++) if (a[i+L*i] == 0.0) { *info = i+1; return; }
    for (int j = 0; j < *nrhs; j++) {
        if (*trans == 'T') { for (int i = 0; i < n; i++) { double t = b[i+B*j];
                for (int k = 0; k < i; k++) t = fma(-a[k+L*i], b[k+B*j], t); b[i+B*j] = t / a[i+L*i]; } }
        else { for (int k = n-1; k >= 0; k--) if (b[k+B*j] != 0.0) { b[k+B*j] /= a[k+L*k]; double bk = b[k+B*j];
                for (int i = 0; i < k; i++) b[i+B*j] = fma(-bk, a[i+L*k], b[i+B*j]); } } } }
